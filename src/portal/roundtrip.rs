//! 双向落点与拒绝回滚。
//!
//! 一次传送围绕一条 [`PortalPair`] 展开：
//!
//! * 入门：从 `pair.source_uid` 走向 `pair.destination_uid`（用 `destination_*`）；
//! * 返回：从 `pair.destination_uid` 沿**同一条配对**反向走回 `pair.source_uid`；
//! * 若引擎拒绝落点：把位置还原到进入前的快照，记 `TeleportDestinationRejected`。
//!
//! 位置用 `[f32; 3]`。应用逻辑 [`apply_trip`] 是纯函数，可完全单测。

use crate::portal::parse::{PortalPair, PortalRegistry};

/// 一次双向传送围绕的配对 + 进入前的位置快照。
#[derive(Debug, Clone, PartialEq)]
pub struct RoundTrip<'a> {
    pub pair: &'a PortalPair,
    /// 进入前的位置快照（用于拒绝时回滚）。
    pub entry_snapshot: [f32; 3],
}

impl<'a> RoundTrip<'a> {
    /// 入门落点 uid（`destination_uid`）。
    pub fn entry_destination(&self) -> u64 {
        self.pair.destination_uid
    }

    /// 返回落点 uid：同一条配对反向，回到 `source_uid`。
    pub fn return_destination(&self) -> u64 {
        self.pair.source_uid
    }

    /// 该配对是否覆盖 `uid`（源端或目的端），用于确认「返回门与出发门同属一个定义」。
    pub fn covers(&self, uid: u64) -> bool {
        self.pair.source_uid == uid || self.pair.destination_uid == uid
    }
}

/// 从注册表为 `uid` 规划一次入门：要求该 uid 恰好只有一条配对（歧义即 fail-closed）。
pub fn resolve_entry<'a>(
    registry: &'a PortalRegistry,
    uid: u64,
    entry_snapshot: [f32; 3],
) -> Option<RoundTrip<'a>> {
    registry.pair_for(uid).map(|pair| RoundTrip {
        pair,
        entry_snapshot,
    })
}

/// 一次落点应用的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct TripResult {
    /// 是否被接受（位置是否真的移动）。
    pub accepted: bool,
    /// 应用后的位置。
    pub position: [f32; 3],
    /// 目标 uid（记录用）。
    pub destination_uid: u64,
    /// 被拒绝时的错误码。
    pub code: Option<&'static str>,
}

impl TripResult {
    /// 供 `event=teleport` 日志用。
    pub fn log_detail(&self) -> String {
        let (code_field, result) = match self.code {
            Some(code) => (format!(" code={code}"), "failed"),
            None => (String::new(), "ok"),
        };
        format!(
            "plugin={} event=teleport destination_uid={} accepted={}{} result={}",
            crate::PLUGIN_NAME, self.destination_uid, self.accepted, code_field, result
        )
    }
}

/// 应用一次落点：接受则移到 `target`，被拒绝则保持 `snapshot`（不改坐标）。
pub fn apply_trip(
    snapshot: [f32; 3],
    target: [f32; 3],
    accepted: bool,
    destination_uid: u64,
) -> TripResult {
    if accepted {
        TripResult {
            accepted: true,
            position: target,
            destination_uid,
            code: None,
        }
    } else {
        TripResult {
            accepted: false,
            position: snapshot,
            destination_uid,
            code: Some("TeleportDestinationRejected"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(source: u64, destination: u64) -> PortalPair {
        PortalPair {
            source_uid: source,
            destination_uid: destination,
            destination_path_first_node_uid: Some(999),
            forward: true,
            company: "ai".to_string(),
            city: "nis".to_string(),
        }
    }

    #[test]
    fn rejection_does_not_change_player_position() {
        let snapshot = [10.0f32, 20.0, 30.0];
        let target = [100.0f32, 200.0, 300.0];
        let result = apply_trip(snapshot, target, false, 200);
        // 拒绝路径：位置保持快照，不变。
        assert_eq!(result.position, snapshot, "rejected trip must not move player");
        assert!(!result.accepted);
        assert_eq!(result.code, Some("TeleportDestinationRejected"));
        assert!(result.log_detail().contains("code=TeleportDestinationRejected"));
    }

    #[test]
    fn acceptance_moves_to_target() {
        let snapshot = [10.0f32, 20.0, 30.0];
        let target = [100.0f32, 200.0, 300.0];
        let result = apply_trip(snapshot, target, true, 200);
        assert_eq!(result.position, target);
        assert!(result.accepted);
        assert_eq!(result.code, None);
        assert!(result.log_detail().contains("result=ok"));
    }

    #[test]
    fn bidirectional_targets_use_same_pair() {
        let p = pair(100, 200);
        let trip = RoundTrip {
            pair: &p,
            entry_snapshot: [0.0, 0.0, 0.0],
        };
        // 入门去 200，返回到 100（同一配对反向）。
        assert_eq!(trip.entry_destination(), 200);
        assert_eq!(trip.return_destination(), 100);
        // 两端都属于这条配对。
        assert!(trip.covers(100) && trip.covers(200));
        assert!(!trip.covers(999));
    }

    #[test]
    fn resolve_entry_from_registry_both_ends() {
        use crate::sii::{self};
        let text = r#"
SiiNunit
{
company_portals_def : p {
 company: ai
 city: nis
 source_portal_uid: 100
 destination_portal_uid: 200
 destination_path_first_node_uid: 300
 destination_path_first_node_forward: true
}
}
"#;
        let registry = PortalRegistry::from_blocks(&sii::parse_sii(text));
        // 从源端 100 规划入门。
        let entry = resolve_entry(&registry, 100, [1.0, 2.0, 3.0]).expect("entry");
        assert_eq!(entry.entry_destination(), 200);
        assert_eq!(entry.return_destination(), 100);
        // 从目的端 200 也能解析到同一条配对（对称），返回目标是 100。
        let back = resolve_entry(&registry, 200, [4.0, 5.0, 6.0]).expect("back");
        assert_eq!(back.pair, entry.pair);
        assert_eq!(back.return_destination(), 100);
        // 未知 uid -> None。
        assert!(resolve_entry(&registry, 12345, [0.0, 0.0, 0.0]).is_none());
    }
}
