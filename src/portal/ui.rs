//! 传送界面与本地化文本提供者。
//!
//! * `lookup("ui/online/portal_teleport.sii")`：返回界面字节。伴随 mod 优先，
//!   没有就用本机自备的内置回退（1.57 原版 `portal_teleport.sii`）。
//! * `text("portal_pml")`：按语言回退——`zh_cn`（及 `zh*`）给中文，其余给英文；
//!   一份缺了就用另一份，不联网。
//!
//! # 内置回退从哪来
//!
//! 仓库**不携带**该界面文件（版权归 SCS Software）。使用者在本机合法持有的游戏
//! 归档里提取后放进 `assets/`，由 `build.rs` 在编译期嵌入；没提供时回退为 `None`，
//! 此时 [`UiProvider`] 会走 [`PatchSource::Unavailable`]，传送界面能力随之降级而不是
//! 崩溃。准备方法见 `docs/ASSETS.md`。

use crate::archive::ArchiveSource;
use crate::data_model::UiPatch;

/// 界面文件路径。
pub const UI_PATH: &str = "ui/online/portal_teleport.sii";
/// 需要的本地化键。
pub const TEXT_KEY: &str = "portal_pml";

/// 1.57 原版 `portal_teleport.sii` 内置回退；本机未提供资产时为 `None`。
///
/// 仓库不携带该文件，需使用者从自己合法持有的游戏归档中提取（见 `docs/ASSETS.md`）。
pub fn embedded_portal_teleport() -> Option<&'static [u8]> {
    crate::assets::portal_teleport_sii()
}

/// 界面字节来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchSource {
    /// 伴随资源包提供。
    Companion,
    /// 本机自备资产，编译期嵌入 DLL。
    Embedded,
    /// 没有可用界面字节（未装伴随包且未准备资产）。
    Unavailable,
}

/// 传送界面/文本提供者。
#[derive(Debug, Clone)]
pub struct UiProvider {
    patch: UiPatch,
    ui_bytes: Vec<u8>,
    source: PatchSource,
    language: String,
}

impl UiProvider {
    /// 构造：伴随 mod 能提供界面字节就优先用，否则用内置回退。默认语言 `en_gb`。
    pub fn new(patch: UiPatch, companion: Option<&mut dyn ArchiveSource>) -> Self {
        let (ui_bytes, source) = match companion {
            Some(source) => match source.read_bytes(UI_PATH) {
                Some(bytes) if !bytes.is_empty() => (bytes, PatchSource::Companion),
                _ => match embedded_portal_teleport() {
                    Some(bytes) => (bytes.to_vec(), PatchSource::Embedded),
                    None => (Vec::new(), PatchSource::Unavailable),
                },
            },
            None => match embedded_portal_teleport() {
                Some(bytes) => (bytes.to_vec(), PatchSource::Embedded),
                None => (Vec::new(), PatchSource::Unavailable),
            },
        };
        Self {
            patch,
            ui_bytes,
            source,
            language: "en_gb".to_string(),
        }
    }

    /// 设置默认语言（供 `text(key)` 使用）。
    pub fn with_language(mut self, language: &str) -> Self {
        self.language = language.to_string();
        self
    }

    /// 界面字节来自哪里。
    pub fn source(&self) -> PatchSource {
        self.source
    }

    /// 按路径取界面字节；只有 `UI_PATH` 有内容，且无可用字节时返回 `None`。
    pub fn lookup(&self, path: &str) -> Option<Vec<u8>> {
        if path == UI_PATH && !self.ui_bytes.is_empty() {
            Some(self.ui_bytes.clone())
        } else {
            None
        }
    }

    /// 当前语言的文本（走 [`Self::text_for`]）。
    pub fn text(&self, key: &str) -> Option<String> {
        let language = self.language.clone();
        self.text_for(&language, key)
    }

    /// 指定语言的文本：`zh*` → 中文，其余 → 英文；一份缺用另一份兜底。
    pub fn text_for(&self, locale: &str, key: &str) -> Option<String> {
        if key != TEXT_KEY {
            return None;
        }
        let primary = if locale.to_ascii_lowercase().starts_with("zh") {
            "zh_cn"
        } else {
            "en_gb"
        };
        let secondary = if primary == "zh_cn" { "en_gb" } else { "zh_cn" };
        for loc in [primary, secondary] {
            if let Some(value) = self
                .patch
                .texts
                .get(loc)
                .and_then(|table| table.get(key))
            {
                return Some(value.clone());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_model::{UiPatch, UiPatchFile};
    use crate::hash_sha256::sha256_hex;
    use std::collections::BTreeMap;

    fn texts() -> BTreeMap<String, BTreeMap<String, String>> {
        let mut texts = BTreeMap::new();
        let mut zh = BTreeMap::new();
        zh.insert("portal_pml".to_string(), "按 E 通过传送门".to_string());
        texts.insert("zh_cn".to_string(), zh);
        let mut en = BTreeMap::new();
        en.insert(
            "portal_pml".to_string(),
            "Press E to travel through the portal".to_string(),
        );
        texts.insert("en_gb".to_string(), en);
        texts
    }

    /// 测试用声明：有本机资产就用真实字节描述，否则退化为一段合成字节。
    fn patch() -> UiPatch {
        let bytes: Vec<u8> = embedded_portal_teleport()
            .map(<[u8]>::to_vec)
            .unwrap_or_else(|| b"SiiNunit\n{\n}\n".to_vec());
        UiPatch {
            schema: 1,
            files: vec![UiPatchFile {
                path: UI_PATH.to_string(),
                bytes: bytes.len() as u64,
                sha256: sha256_hex(&bytes),
            }],
            texts: texts(),
        }
    }

    struct MemSource(Vec<u8>);
    impl ArchiveSource for MemSource {
        fn read_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
            if path == UI_PATH {
                Some(self.0.clone())
            } else {
                None
            }
        }
        fn contains(&self, path: &str) -> bool {
            path == UI_PATH
        }
    }

    /// 有本机资产时：内置回退必须与 `ui-patch.json` 的声明（字节数 + SHA-256）
    /// 完全一致。资产缺失时该用例明确跳过（仓库不携带该文件）。
    ///
    /// 注意：长度**不写死**。同一份 SII 在不同工具/换行转换下字节数会变
    /// （1.57 归档内是 LF，1411 字节；经 CRLF 转换的副本是 1500 字节），
    /// 因此唯一可信的判据是「与本地 ui-patch.json 声明一致」。
    #[test]
    fn embedded_fallback_matches_local_ui_patch() {
        let Some(bytes) = embedded_portal_teleport() else {
            eprintln!(
                "skip: portal_teleport.sii not prepared locally ({} missing); see docs/ASSETS.md",
                crate::assets::missing().join(", ")
            );
            return;
        };
        let Some(patch_bytes) = crate::assets::ui_patch_json() else {
            eprintln!("skip: ui-patch.json not prepared locally; see docs/ASSETS.md");
            return;
        };
        let patch = serde_json::from_slice::<UiPatch>(patch_bytes).expect("ui-patch.json parses");
        assert_eq!(patch.files.len(), 1);
        assert_eq!(
            patch.files[0].path.as_str(), UI_PATH,
            "声明里的路径必须是 {UI_PATH}"
        );
        assert_eq!(
            patch.files[0].bytes,
            bytes.len() as u64,
            "声明的字节数与实际嵌入的字节数不符"
        );
        assert_eq!(
            patch.files[0].sha256,
            sha256_hex(bytes),
            "声明的 SHA-256 与实际嵌入字节不符"
        );
        let provider = UiProvider::new(patch, None);
        assert_eq!(provider.source(), PatchSource::Embedded);
        assert_eq!(provider.lookup(UI_PATH).unwrap().len(), bytes.len());
    }

    /// 没有资产也没有伴随包时，必须走 `Unavailable` 并让 `lookup` 返回 `None`，
    /// 而不是给出空字节冒充成功。
    #[test]
    fn absent_assets_degrade_to_unavailable() {
        if embedded_portal_teleport().is_some() {
            eprintln!("skip: local assets present, Unavailable path not reachable here");
            return;
        }
        let provider = UiProvider::new(patch(), None);
        assert_eq!(provider.source(), PatchSource::Unavailable);
        assert!(provider.lookup(UI_PATH).is_none(), "空字节不得冒充可用界面");
    }

    #[test]
    fn text_hit_for_zh_and_en() {
        let provider = UiProvider::new(patch(), None);
        // 命中：zh_cn → 中文。
        assert_eq!(provider.text_for("zh_cn", TEXT_KEY).as_deref(), Some("按 E 通过传送门"));
        // 命中：en_gb → 英文。
        assert_eq!(
            provider.text_for("en_gb", TEXT_KEY).as_deref(),
            Some("Press E to travel through the portal")
        );
        // zh_CN 大写/区域变体也走中文。
        assert_eq!(provider.text_for("zh_TW", TEXT_KEY).as_deref(), Some("按 E 通过传送门"));
    }

    #[test]
    fn text_fallback_for_other_languages_is_english() {
        let provider = UiProvider::new(patch(), None);
        // 非 zh 语言 → 英文回退。
        assert_eq!(
            provider.text_for("de_de", TEXT_KEY).as_deref(),
            Some("Press E to travel through the portal")
        );
        // 未知键 → None。
        assert_eq!(provider.text_for("zh_cn", "other_key"), None);
        // 默认语言 en_gb 时 text() 给英文。
        assert_eq!(
            provider.text(TEXT_KEY).as_deref(),
            Some("Press E to travel through the portal")
        );
        assert_eq!(
            provider.clone().with_language("zh_cn").text(TEXT_KEY).as_deref(),
            Some("按 E 通过传送门")
        );
    }

    #[test]
    fn companion_bytes_take_priority_over_embedded() {
        let companion_bytes = b"SiiNunit\n{\n// companion-provided ui\n}\n".to_vec();
        let mut companion = MemSource(companion_bytes.clone());
        let provider = UiProvider::new(patch(), Some(&mut companion));
        assert_eq!(provider.source(), PatchSource::Companion);
        assert_eq!(provider.lookup(UI_PATH).unwrap(), companion_bytes);
    }

    #[test]
    fn unknown_path_returns_none() {
        let provider = UiProvider::new(patch(), None);
        assert!(provider.lookup("ui/online/other.sii").is_none());
    }
}
