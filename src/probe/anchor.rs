//! 把探测到的候选地址收敛成 [`AnchorSet`]；解析不到就 fail-closed。
//!
//! 三个锚点：
//!
//! * `portal_ui_lookup`：引擎查询门界面的调用点；
//! * `portal_activate`：按 E 后进入传送的调用点；
//! * `cargo_market_slot`：市场槽位注册点。
//!
//! 每个锚点都由「一个或多个字符串 needle」定位：只有恰好一个 needle 命中、且
//! 命中数在可接受范围时才算解析成功；否则该字段留 `None`，记 `AnchorUnresolved`
//! 与缺失项名，对应能力不装（fail-closed）。
//!
//! 「签名人为改坏 → 该能力关闭且日志有证据」：由 [`resolve_anchors`] 在命中为 0
//! 或候选为空时返回含 `AnchorUnresolved` 的 [`AnchorSet`]，[`AnchorSet::ability_for_portal`]
//! 与 [`AnchorSet::ability_for_cargo`] 据此返回 `false`。

use std::fmt;

use crate::probe::image::{ModuleImage, PeSection};
use crate::probe::signature::find_string;

/// 一个锚点的地址（候选地址）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address(pub u64);

/// 某个锚点用哪些字符串 needle 定位，以及命中的地址来源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorSpec {
    /// 锚点名（用于日志）。
    pub name: &'static str,
    /// 依次尝试的 needle（第一个有命中的才算）。
    pub needles: &'static [&'static [u8]],
}

/// 单个锚点的解析结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorEvidence {
    pub name: &'static str,
    /// 命中用的 needle（若有）。
    pub needle: Option<String>,
    /// 命中次数。
    pub hits: usize,
    /// 收敛到的候选地址（若唯一）。
    pub address: Option<Address>,
}

/// 三个锚点的收敛结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnchorSet {
    pub portal_ui_lookup: Option<Address>,
    pub portal_activate: Option<Address>,
    pub cargo_market_slot: Option<Address>,
    pub evidence: Vec<AnchorEvidence>,
    /// 解析失败的锚点名。
    pub unresolved: Vec<&'static str>,
    /// 经可信度闸门判为不可写、已置 `None` 的锚点名（`resolve_anchors_checked` 填写）。
    pub untrusted: Vec<&'static str>,
}

/// 锚点解析错误（主要用于空输入等边界）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorError {
    EmptyImage,
}

impl fmt::Display for AnchorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnchorError::EmptyImage => write!(f, "镜像为空"),
        }
    }
}

impl std::error::Error for AnchorError {}

impl AnchorSet {
    /// 传送能力是否可装：`portal_ui_lookup` 与 `portal_activate` 都解析到才装。
    pub fn ability_for_portal(&self) -> bool {
        self.portal_ui_lookup.is_some() && self.portal_activate.is_some()
    }

    /// 货物能力是否可装：`cargo_market_slot` 解析到才装。
    pub fn ability_for_cargo(&self) -> bool {
        self.cargo_market_slot.is_some()
    }

    /// 供 `event=anchor` 日志用的明细行列表（每个缺失锚点一行）。
    pub fn unresolved_log_details(&self) -> Vec<String> {
        self.unresolved
            .iter()
            .map(|name| {
                format!(
                    "plugin={} reason=AnchorUnresolved anchor={name} result=failed",
                    crate::PLUGIN_NAME
                )
            })
            .collect()
    }
}

/// 默认的锚点规格（needle 来自真实 1.62.3.3 主模块扫描）。
///
/// 这些字符串在 `eurotrucks2.exe` 里分别命中 4 / 6 / 1 处（`portal_teleport`、
/// `company_portals_def`、`freight_market`）；具体到「调用点」的收敛需要运行期结合
/// 节区与反汇编，本模块只负责把「字符串命中」收敛成一个候选地址并决定是否
/// fail-closed。`cargo_data` 之类过于常见的串（66 处）不适合定位单个锚点。
pub const DEFAULT_SPECS: &[AnchorSpec] = &[
    AnchorSpec {
        name: "portal_ui_lookup",
        needles: &[b"portal_teleport"],
    },
    AnchorSpec {
        name: "portal_activate",
        needles: &[b"company_portals_def"],
    },
    AnchorSpec {
        name: "cargo_market_slot",
        needles: &[b"freight_market"],
    },
];

/// 可信度闸门的输入：主模块镜像（基址 + 节区表）。生产用主模块，
/// 测试可注入真实 exe 的 PE 头（基址给 0），或构造的节区表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedAddresses {
    pub base: u64,
    pub sections: Vec<PeSection>,
}

impl TrustedAddresses {
    pub fn new(base: u64, sections: Vec<PeSection>) -> Self {
        Self { base, sections }
    }

    /// 单地址判定，委托给 [`crate::portal::hook::is_slot_writable`]。
    pub fn is_writable(&self, address: u64) -> bool {
        crate::portal::hook::is_slot_writable(address, &self.sections, self.base)
    }
}

/// 在镜像字节上按规格收敛锚点。
///
/// `max_hits`：某 needle 命中数超过这个阈值就视为「候选过多、无法唯一收敛」，
/// 该锚点记未解析（fail-closed），而不是瞎挑一个。
pub fn resolve_anchors(image: &[u8], specs: &[AnchorSpec], max_hits: usize) -> AnchorSet {
    let mut set = AnchorSet::default();
    for spec in specs {
        let mut evidence = AnchorEvidence {
            name: spec.name,
            needle: None,
            hits: 0,
            address: None,
        };
        let mut resolved = None;
        for needle in spec.needles {
            let hits = find_string(image, needle);
            if hits.is_empty() {
                continue;
            }
            evidence.needle = Some(String::from_utf8_lossy(needle).into_owned());
            evidence.hits = hits.len();
            if hits.len() <= max_hits {
                // 收敛到一个候选地址：取第一处命中（作为候选，运行期再反汇编精定位）。
                resolved = Some(Address(hits[0] as u64));
                evidence.address = resolved;
            }
            break;
        }
        if resolved.is_none() {
            set.unresolved.push(spec.name);
        }
        set.evidence.push(evidence);
        match spec.name {
            "portal_ui_lookup" => set.portal_ui_lookup = resolved,
            "portal_activate" => set.portal_activate = resolved,
            "cargo_market_slot" => set.cargo_market_slot = resolved,
            _ => {}
        }
    }
    set
}

/// 命中偏移的坐标系：从磁盘读 exe 时是文件偏移，从内存读模块时已是 RVA。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorOffsetBasis {
    /// `find_string` 的命中是磁盘文件偏移，需经 `rva_for_file_offset` 换算。
    FileOffset,
    /// `find_string` 的命中是相对模块基址的 RVA（内存镜像）。
    Rva,
}

/// 带可信度闸门的锚点收敛（fail-closed）。
///
/// 与 [`resolve_anchors`] 的区别：每个候选地址先换算成运行时 VA，再交给
/// [`TrustedAddresses::is_writable`] 判定；不可信的直接置 `None`，记入 `untrusted`，
/// 并在 `unresolved` 里留下锚点名（因而 `ability_for_*` 为假）。
///
/// `basis` 决定命中偏移怎么换算成 VA：
/// * [`AnchorOffsetBasis::FileOffset`]：`rva_for_file_offset(off)` + base（读磁盘 exe）；
/// * [`AnchorOffsetBasis::Rva`]：`off` + base（读内存模块镜像，命中即 RVA）。
///
/// 这把 `.rdata` 字符串常量偏移挡在 `hook::install` 之外：真实 1.62.3.3 上四个
/// `portal_teleport` 命中都落在 `.rdata`，全部被判为不可信。
pub fn resolve_anchors_checked(
    image: &[u8],
    module: &ModuleImage,
    specs: &[AnchorSpec],
    max_hits: usize,
    trusted: &TrustedAddresses,
    basis: AnchorOffsetBasis,
) -> AnchorSet {
    let mut set = resolve_anchors(image, specs, max_hits);
    let mut untrusted: Vec<&'static str> = Vec::new();

    // 先取出三个候选（此时不再借用 set），逐个过闸门。
    let candidates: [(&'static str, Option<Address>); 3] = [
        ("portal_ui_lookup", set.portal_ui_lookup),
        ("portal_activate", set.portal_activate),
        ("cargo_market_slot", set.cargo_market_slot),
    ];
    for (name, slot) in candidates {
        let Some(address) = slot else {
            continue;
        };
        let runtime_va = match basis {
            AnchorOffsetBasis::FileOffset => module
                .rva_for_file_offset(address.0)
                .map(|rva| trusted.base + rva),
            AnchorOffsetBasis::Rva => Some(trusted.base + address.0),
        };
        let is_trusted = runtime_va.map(|va| trusted.is_writable(va)).unwrap_or(false);
        if is_trusted {
            continue;
        }
        match name {
            "portal_ui_lookup" => set.portal_ui_lookup = None,
            "portal_activate" => set.portal_activate = None,
            "cargo_market_slot" => set.cargo_market_slot = None,
            _ => {}
        }
        if !set.unresolved.contains(&name) {
            set.unresolved.push(name);
        }
        if !untrusted.contains(&name) {
            untrusted.push(name);
        }
    }

    set.untrusted = untrusted;
    set
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 可选的 `eurotrucks2.exe`：由环境变量 `ETS2_TEST_GAME_DIR` 指定其所在游戏目录。
    fn eurotrucks2() -> Option<PathBuf> {
        let root = PathBuf::from(std::env::var_os("ETS2_TEST_GAME_DIR")?);
        let path = root.join("bin").join("win_x64").join("eurotrucks2.exe");
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    fn spec(name: &'static str, needle: &'static [u8]) -> AnchorSpec {
        AnchorSpec {
            name,
            needles: Box::leak(vec![needle].into_boxed_slice()),
        }
    }

    #[test]
    fn resolves_all_anchors_on_real_exe_with_generous_threshold() {
        let Some(path) = eurotrucks2() else {
            eprintln!("skip: eurotrucks2.exe not present");
            return;
        };
        let bytes = std::fs::read(&path).expect("read exe");
        // 阈值给到 40，三个 needle（4/6/33）都能收敛。
        let set = resolve_anchors(&bytes, DEFAULT_SPECS, 40);
        assert!(set.ability_for_portal(), "portal ability should be on");
        assert!(set.ability_for_cargo(), "cargo ability should be on");
        assert!(set.unresolved.is_empty(), "{:?}", set.unresolved);
        assert!(set.portal_ui_lookup.is_some());
        assert!(set.cargo_market_slot.is_some());
    }

    #[test]
    fn broken_signature_fails_closed_with_anchorunresolved() {
        let Some(path) = eurotrucks2() else {
            eprintln!("skip: eurotrucks2.exe not present");
            return;
        };
        let bytes = std::fs::read(&path).expect("read exe");
        // 把 portal 相关的 needle 人为改坏（不存在的字符串），该能力应关闭。
        let bad_specs: &[AnchorSpec] = Box::leak(
            vec![
                spec("portal_ui_lookup", b"this_needle_does_not_exist_xyz"),
                spec("portal_activate", b"also_missing_abc_123"),
                spec("cargo_market_slot", b"freight_market"),
            ]
            .into_boxed_slice(),
        );
        let set = resolve_anchors(&bytes, bad_specs, 40);
        assert!(!set.ability_for_portal(), "portal ability must be OFF");
        assert!(set.ability_for_cargo(), "cargo ability stays on");
        assert!(set.unresolved.contains(&"portal_ui_lookup"));
        assert!(set.unresolved.contains(&"portal_activate"));
        let details = set.unresolved_log_details();
        assert!(
            details.iter().any(|d| d.contains("reason=AnchorUnresolved")
                && d.contains("anchor=portal_ui_lookup")),
            "{details:?}"
        );
    }

    #[test]
    fn too_many_hits_fails_closed() {
        // 构造一段含 3 个 "portal_teleport" 的假镜像，阈值设 2 → 未解析。
        let image = b"xportal_teleportyportal_teleportzportal_teleport";
        let specs: &[AnchorSpec] = Box::leak(
            vec![spec("portal_ui_lookup", b"portal_teleport")].into_boxed_slice(),
        );
        let set = resolve_anchors(image, specs, 2);
        assert!(set.portal_ui_lookup.is_none());
        assert_eq!(set.unresolved, vec!["portal_ui_lookup"]);
        assert!(!set.ability_for_portal());
    }

    #[test]
    fn missing_needle_leaves_single_anchor_none() {
        let specs: &[AnchorSpec] =
            Box::leak(vec![spec("cargo_market_slot", b"absent")].into_boxed_slice());
        let set = resolve_anchors(b"nothing here", specs, 10);
        assert!(set.cargo_market_slot.is_none());
        assert!(!set.ability_for_cargo());
    }

    fn image_with(needle: &[u8], at: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; at + needle.len() + 16];
        bytes[at..at + needle.len()].copy_from_slice(needle);
        bytes
    }

    /// 造一个「文件偏移落在 .rdata 映射里」的镜像 + 节区表：
    /// 返回 (镜像字节, ModuleImage, TrustedAddresses, 命中文件偏移)。
    fn rdata_fixture() -> (Vec<u8>, ModuleImage, TrustedAddresses, usize) {
        use crate::probe::image::PeInfo;
        // .rdata：文件偏移 0x400，大小 0x2000，RVA 0x2000，只读不可写。
        let hit_offset = 0x500usize;
        let image = image_with(b"portal_teleport", hit_offset);
        let info = PeInfo {
            is_64_bit: true,
            size_of_image: 0x8000,
            size_of_headers: 0x400,
            sections: vec![PeSection {
                name: ".rdata".to_string(),
                rva: 0x2000,
                virtual_size: 0x2000,
                raw_size: 0x2000,
                raw_ptr: 0x400,
                readable: true,
                executable: false,
                writable: false,
            }],
        };
        let module = ModuleImage::from_pe(0, &info);
        let trusted = TrustedAddresses::new(0, info.sections.clone());
        (image, module, trusted, hit_offset)
    }

    #[test]
    fn checked_gate_marks_rdata_hit_untrusted_and_fails_closed() {
        let (image, module, trusted, _hit) = rdata_fixture();
        let specs: &[AnchorSpec] =
            Box::leak(vec![spec("portal_ui_lookup", b"portal_teleport")].into_boxed_slice());
        let set = resolve_anchors_checked(&image, &module, specs, 40, &trusted, AnchorOffsetBasis::FileOffset);
        assert!(set.portal_ui_lookup.is_none(), "untrusted .rdata slot must be dropped");
        assert!(set.untrusted.contains(&"portal_ui_lookup"));
        assert!(set.unresolved.contains(&"portal_ui_lookup"));
        assert!(!set.ability_for_portal());
        let details = set.unresolved_log_details();
        assert!(
            details.iter().any(|d| d.contains("reason=AnchorUnresolved")),
            "{details:?}"
        );
    }

    #[test]
    fn checked_gate_allows_writable_data_hit() {
        use crate::probe::image::PeInfo;
        // 命中落在可写 .data：文件偏移 0x500 → RVA 0x2000。
        let image = image_with(b"freight_market", 0x500);
        let info = PeInfo {
            is_64_bit: true,
            size_of_image: 0x8000,
            size_of_headers: 0x400,
            sections: vec![PeSection {
                name: ".data".to_string(),
                rva: 0x2000,
                virtual_size: 0x2000,
                raw_size: 0x2000,
                raw_ptr: 0x400,
                readable: true,
                executable: false,
                writable: true,
            }],
        };
        let module = ModuleImage::from_pe(0, &info);
        let trusted = TrustedAddresses::new(0, info.sections.clone());
        let specs: &[AnchorSpec] =
            Box::leak(vec![spec("cargo_market_slot", b"freight_market")].into_boxed_slice());
        let set = resolve_anchors_checked(&image, &module, specs, 40, &trusted, AnchorOffsetBasis::FileOffset);
        assert!(set.cargo_market_slot.is_some(), "writable .data slot must be kept");
        assert!(set.untrusted.is_empty());
        assert!(set.ability_for_cargo());
    }

    #[test]
    fn real_exe_portal_hits_are_all_untrusted() {
        let Some(path) = eurotrucks2() else {
            eprintln!("skip: eurotrucks2.exe not present");
            return;
        };
        let bytes = std::fs::read(&path).expect("read exe");
        let info = crate::probe::image::parse_pe(&bytes).expect("parse pe");
        let module = ModuleImage::from_pe(0, &info);
        let trusted = TrustedAddresses::new(0, info.sections.clone());
        let set = resolve_anchors_checked(&bytes, &module, DEFAULT_SPECS, 40, &trusted, AnchorOffsetBasis::FileOffset);
        // 四个 portal_teleport 命中都在 .rdata，portal 两个锚点必被判不可信。
        assert!(set.portal_ui_lookup.is_none(), ".rdata hit must be untrusted");
        assert!(set.portal_activate.is_none(), ".rdata hit must be untrusted");
        assert!(set.untrusted.contains(&"portal_ui_lookup"));
        assert!(!set.ability_for_portal(), "portal must fail closed on real exe");
    }
}
