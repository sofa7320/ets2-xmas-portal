//! 插件接管：按落点 uid 写玩家坐标（情形 B）。
//!
//! 背景（见 `research/root-cause-2026-12-09.md`、`research/fix-axis-decision.md`）：
//! 引擎原生的「传送后加载 `portal` 载入画面」路径在 1.62 上必然触发空字符串数组越界。
//! 修法是**不再走引擎原生传送**（伴随 mod 不再提供 `ui/online/portal_teleport.sii`），
//! 改由插件在 `frame_start` 里读「传送请求」，按配对表查落点，校验合理性后
//! 由**唯一写者**写玩家坐标。
//!
//! 本模块是纯逻辑：坐标写入通过 [`CoordWriter`] trait 注入，因此可脱离引擎全部单测；
//! 真实实现（写玩家结构的写指针）由接线层提供，本模块只负责「查落点 + 校验 + 单写者」。
//!
//! 约束（保证保持性）：
//! * 只有配对表里**唯一命中**的 uid 才给落点；未知/歧义 fail-closed 返回 `None`；
//! * 落点坐标必须**有限且在世界合理范围内**，否则拒绝、不写；
//! * 写入通过 [`TeleportWriter::frame_start_apply`] 执行，调用方保证单线程 `frame_start`。

use crate::portal::parse::{PortalDefRegistry, PortalRegistry};

/// 世界坐标合理范围（米）。ETS2 欧洲地图约 ±1.0e6；留足余量仍拒绝明显非法值。
pub const WORLD_COORD_MIN: f32 = -1.0e6;
pub const WORLD_COORD_MAX: f32 = 1.0e6;
/// 高度（Y）合理范围（米）：海平面以下与高空的粗界。
pub const WORLD_HEIGHT_MIN: f32 = -1.0e4;
pub const WORLD_HEIGHT_MAX: f32 = 1.0e4;

/// 坐标写入失败原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteReject {
    /// uid 不在配对表，或配对歧义。
    UnknownOrAmbiguousPortal,
    /// 落点坐标不可用（配对表里拿不到该 uid 的位置定义）。
    DestinationUnavailable,
    /// 落点坐标不在合理范围。
    DestinationOutOfRange,
    /// 写指针拒绝或不接受（后端）。
    WriterRejected,
}

impl WriteReject {
    pub fn as_str(self) -> &'static str {
        match self {
            WriteReject::UnknownOrAmbiguousPortal => "UnknownOrAmbiguousPortal",
            WriteReject::DestinationUnavailable => "DestinationUnavailable",
            WriteReject::DestinationOutOfRange => "DestinationOutOfRange",
            WriteReject::WriterRejected => "WriterRejected",
        }
    }
}

/// 坐标写入后端（真实实现写玩家结构；测试用假后端）。
pub trait CoordWriter {
    /// 尝试把玩家坐标写成 `target`；后端接受返回 `true`。
    fn write_position(&mut self, target: [f32; 3]) -> bool;
}

/// 一次传送写入的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct WriteOutcome {
    /// 目标 uid。
    pub destination_uid: u64,
    /// 写入后的位置（被拒时为当前/快照位置）。
    pub position: [f32; 3],
    /// 是否成功写入。
    pub written: bool,
    /// 被拒原因。
    pub reject: Option<WriteReject>,
}

impl WriteOutcome {
    /// 供 `event=teleport` 日志用。
    pub fn log_detail(&self) -> String {
        match self.reject {
            None => format!(
                "plugin={} event=teleport mode=plugin destination_uid={} pos=[{:.1};{:.1};{:.1}] result=ok",
                crate::PLUGIN_NAME,
                self.destination_uid,
                self.position[0],
                self.position[1],
                self.position[2]
            ),
            Some(code) => format!(
                "plugin={} event=teleport mode=plugin destination_uid={} result=failed code={}",
                crate::PLUGIN_NAME,
                self.destination_uid,
                code.as_str()
            ),
        }
    }
}

/// 落点是否在合理范围内（有限、非 NaN、在界内）。
pub fn is_position_sane(target: [f32; 3]) -> bool {
    if !target.iter().all(|v| v.is_finite()) {
        return false;
    }
    let [x, y, z] = target;
    (WORLD_COORD_MIN..=WORLD_COORD_MAX).contains(&x)
        && (WORLD_HEIGHT_MIN..=WORLD_HEIGHT_MAX).contains(&y)
        && (WORLD_COORD_MIN..=WORLD_COORD_MAX).contains(&z)
}

/// 插件接管传送写入器：持有配对表与坐标定义表。
pub struct TeleportWriter<'a> {
    pairs: &'a PortalRegistry,
    defs: &'a PortalDefRegistry,
}

impl<'a> TeleportWriter<'a> {
    pub fn new(pairs: &'a PortalRegistry, defs: &'a PortalDefRegistry) -> Self {
        Self { pairs, defs }
    }

    /// 解析 `uid` 的另一端 uid（唯一命中才返回）。
    fn resolve_destination(&self, uid: u64) -> Option<u64> {
        self.pairs.opposite_uid(uid)
    }

    /// 解析 `uid` 的落点坐标（来自配对另一端的位置定义）。
    fn destination_position(&self, uid: u64) -> Option<[f32; 3]> {
        let other = self.resolve_destination(uid)?;
        self.defs.get(other).map(|def| def.position)
    }

    /// 计算一次写入的结果（不实际写）：供预检与单测。
    pub fn plan(&self, uid: u64, current: [f32; 3]) -> WriteOutcome {
        match self.destination_position(uid) {
            None => {
                // 区分「配对未知」与「配对有但对端无位置定义」。
                let reject = if self.resolve_destination(uid).is_none() {
                    WriteReject::UnknownOrAmbiguousPortal
                } else {
                    WriteReject::DestinationUnavailable
                };
                WriteOutcome {
                    destination_uid: uid,
                    position: current,
                    written: false,
                    reject: Some(reject),
                }
            }
            Some(target) if !is_position_sane(target) => WriteOutcome {
                destination_uid: uid,
                position: current,
                written: false,
                reject: Some(WriteReject::DestinationOutOfRange),
            },
            Some(target) => WriteOutcome {
                destination_uid: uid,
                position: target,
                written: true,
                reject: None,
            },
        }
    }

    /// 在 `frame_start` 里执行一次传送写入：先 plan，合理才交给后端写。
    ///
    /// 调用方（唯一的 `frame_start` 回调线程）保证不会并发调用，从而满足
    /// 「单写者」要求；本方法自身不再加锁。
    pub fn frame_start_apply(
        &self,
        uid: u64,
        current: [f32; 3],
        writer: &mut dyn CoordWriter,
    ) -> WriteOutcome {
        let plan = self.plan(uid, current);
        if !plan.written {
            return plan;
        }
        if writer.write_position(plan.position) {
            plan
        } else {
            WriteOutcome {
                destination_uid: uid,
                position: current,
                written: false,
                reject: Some(WriteReject::WriterRejected),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sii;

    fn registries(pairs_text: &str, defs_text: &str) -> (PortalRegistry, PortalDefRegistry) {
        (
            PortalRegistry::from_blocks(&sii::parse_sii(pairs_text)),
            PortalDefRegistry::from_blocks(&sii::parse_sii(defs_text)),
        )
    }

    fn sample() -> (PortalRegistry, PortalDefRegistry) {
        let pairs = r#"
SiiNunit
{
company_portals_def : p {
 company: ai
 city: nis
 source_portal_uid: 100
 destination_portal_uid: 200
}
}
"#;
        let defs = r#"
SiiNunit
{
portal_def : d1 {
 item_uid: 100
 placement: (&c723b9e9, &42cc4600, &c718f7c1) (&bf3504f1; 0, &bf3504f3, 0)
}
portal_def : d2 {
 item_uid: 200
 placement: (&40000000, &41200000, &c0000000) (&bf3504f1; 0, &bf3504f3, 0)
}
}
"#;
        registries(pairs, defs)
    }

    struct FakeWriter {
        accept: bool,
        writes: Vec<[f32; 3]>,
    }
    impl CoordWriter for FakeWriter {
        fn write_position(&mut self, target: [f32; 3]) -> bool {
            if self.accept {
                self.writes.push(target);
                true
            } else {
                false
            }
        }
    }

    #[test]
    fn success_writes_destination_position() {
        let (pairs, defs) = sample();
        let w = TeleportWriter::new(&pairs, &defs);
        let mut backend = FakeWriter { accept: true, writes: Vec::new() };
        let outcome = w.frame_start_apply(100, [0.0, 0.0, 0.0], &mut backend);
        assert!(outcome.written, "{outcome:?}");
        assert_eq!(outcome.reject, None);
        assert_eq!(backend.writes.len(), 1);
        // 落点来自 uid 200 的定义（2.0, 10.0, -2.0）。
        assert!((outcome.position[0] - 2.0).abs() < 1e-3, "{outcome:?}");
        assert!((outcome.position[1] - 10.0).abs() < 1e-3, "{outcome:?}");
        assert!((outcome.position[2] + 2.0).abs() < 1e-3, "{outcome:?}");
        assert!(outcome.log_detail().contains("result=ok"));
    }

    #[test]
    fn unknown_portal_is_rejected_and_writes_nothing() {
        let (pairs, defs) = sample();
        let w = TeleportWriter::new(&pairs, &defs);
        let mut backend = FakeWriter { accept: true, writes: Vec::new() };
        let outcome = w.frame_start_apply(999, [1.0, 2.0, 3.0], &mut backend);
        assert!(!outcome.written);
        assert_eq!(outcome.reject, Some(WriteReject::UnknownOrAmbiguousPortal));
        assert!(backend.writes.is_empty(), "rejected must not call writer");
        assert_eq!(outcome.position, [1.0, 2.0, 3.0], "position unchanged on reject");
        assert!(outcome.log_detail().contains("code=UnknownOrAmbiguousPortal"));
    }

    #[test]
    fn out_of_range_destination_is_rejected() {
        let pairs = r#"
SiiNunit
{
company_portals_def : p {
 source_portal_uid: 100
 destination_portal_uid: 200
}
}
"#;
        // 200 的坐标落在范围外（X 太大）。
        let defs = r#"
SiiNunit
{
portal_def : d2 {
 item_uid: 200
 placement: (&7f7fffff, &41200000, &c0000000) (&bf3504f1; 0, &bf3504f3, 0)
}
}
"#;
        let (pairs_reg, defs_reg) = registries(pairs, defs);
        let w = TeleportWriter::new(&pairs_reg, &defs_reg);
        let mut backend = FakeWriter { accept: true, writes: Vec::new() };
        let outcome = w.frame_start_apply(100, [0.0, 0.0, 0.0], &mut backend);
        // X 约为 3.4e38 > 上限 → 拒绝。
        assert!(!outcome.written);
        assert!(
            matches!(
                outcome.reject,
                Some(WriteReject::DestinationOutOfRange) | Some(WriteReject::DestinationUnavailable)
            ),
            "{outcome:?}"
        );
        assert!(backend.writes.is_empty());
    }

    #[test]
    fn writer_rejection_keeps_position() {
        let (pairs, defs) = sample();
        let w = TeleportWriter::new(&pairs, &defs);
        let mut backend = FakeWriter { accept: false, writes: Vec::new() };
        let outcome = w.frame_start_apply(100, [5.0, 5.0, 5.0], &mut backend);
        assert!(!outcome.written);
        assert_eq!(outcome.reject, Some(WriteReject::WriterRejected));
        assert_eq!(outcome.position, [5.0, 5.0, 5.0]);
    }

    #[test]
    fn ambiguous_pair_is_fail_closed() {
        // 100 同时连到 200 与 300 → 歧义 → 拒绝。
        let pairs = r#"
SiiNunit
{
company_portals_def : a {
 source_portal_uid: 100
 destination_portal_uid: 200
}
company_portals_def : b {
 source_portal_uid: 100
 destination_portal_uid: 300
}
}
"#;
        let defs = r#"
SiiNunit
{
portal_def : d2 { item_uid: 200
 placement: (&40000000, &41200000, &c0000000) (&bf3504f1; 0, &bf3504f3, 0) }
portal_def : d3 { item_uid: 300
 placement: (&40400000, &41200000, &c0000000) (&bf3504f1; 0, &bf3504f3, 0) }
}
"#;
        let (pairs_reg, defs_reg) = registries(pairs, defs);
        let w = TeleportWriter::new(&pairs_reg, &defs_reg);
        let mut backend = FakeWriter { accept: true, writes: Vec::new() };
        let outcome = w.frame_start_apply(100, [0.0, 0.0, 0.0], &mut backend);
        assert!(!outcome.written);
        assert_eq!(outcome.reject, Some(WriteReject::UnknownOrAmbiguousPortal));
    }

    #[test]
    fn is_position_sane_rejects_non_finite() {
        assert!(is_position_sane([0.0, 0.0, 0.0]));
        assert!(!is_position_sane([f32::NAN, 0.0, 0.0]));
        assert!(!is_position_sane([f32::INFINITY, 0.0, 0.0]));
        assert!(!is_position_sane([2.0e6, 0.0, 0.0])); // 超范围
        assert!(!is_position_sane([0.0, 1.0e5, 0.0])); // 高度超范围
    }
}
