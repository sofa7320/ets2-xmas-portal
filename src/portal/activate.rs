//! 传送请求的状态机与落点写入。
//!
//! 状态：`Idle → Pending{uid, since} → Applied | Rejected{code}`。
//!
//! * 未知 uid（不在配对表）→ 返回 [`PortalError::UnknownPortal`]，状态不变、不写落点；
//! * `Pending` 期间同一 uid 再次请求 → 复用当前 `Pending`，不排队二次传送；
//! * `Pending` 超过 5 秒未到终态 → [`RejectCode::TeleportTimeout`]；
//! * `Pending` 期间不同 uid 请求 → [`PortalError::Busy`]，状态不变。
//!
//! 时间以毫秒注入（`now_ms`），因此可脱离引擎单测全部转移。

use std::fmt;

use crate::portal::teleport_writer::{CoordWriter, TeleportWriter, WriteOutcome, WriteReject};

/// `Pending` 超时（毫秒）：5 秒。
pub const TELEPORT_TIMEOUT_MS: u64 = 5_000;

/// 拒绝原因码（与设计错误表一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectCode {
    TeleportTimeout,
    TeleportDestinationRejected,
    UnknownPortal,
}

impl RejectCode {
    pub fn as_str(self) -> &'static str {
        match self {
            RejectCode::TeleportTimeout => "TeleportTimeout",
            RejectCode::TeleportDestinationRejected => "TeleportDestinationRejected",
            RejectCode::UnknownPortal => "UnknownPortal",
        }
    }
}

/// 激活状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivateState {
    Idle,
    Pending { uid: u64, since_ms: u64 },
    Applied { uid: u64 },
    Rejected { uid: u64, code: RejectCode },
}

impl ActivateState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, ActivateState::Applied { .. } | ActivateState::Rejected { .. })
    }
    pub fn uid(&self) -> Option<u64> {
        match self {
            ActivateState::Idle => None,
            ActivateState::Pending { uid, .. }
            | ActivateState::Applied { uid }
            | ActivateState::Rejected { uid, .. } => Some(*uid),
        }
    }
}

/// 传送请求错误（不属于「终态」的即时拒绝）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalError {
    UnknownPortal(u64),
    Busy,
    InvalidTransition,
}

impl fmt::Display for PortalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PortalError::UnknownPortal(uid) => write!(f, "未知传送门 uid={uid}"),
            PortalError::Busy => write!(f, "传送进行中，拒绝新的 uid"),
            PortalError::InvalidTransition => write!(f, "非法的状态转移"),
        }
    }
}

impl std::error::Error for PortalError {}

/// 一次请求的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestOutcome {
    /// 新进入 Pending。
    Started,
    /// Pending 期间同 uid 复用。
    Reused,
}

/// 传送状态机。
#[derive(Debug, Clone)]
pub struct TeleportStateMachine {
    state: ActivateState,
    timeout_ms: u64,
}

impl Default for TeleportStateMachine {
    fn default() -> Self {
        Self::new(TELEPORT_TIMEOUT_MS)
    }
}

impl TeleportStateMachine {
    pub fn new(timeout_ms: u64) -> Self {
        Self {
            state: ActivateState::Idle,
            timeout_ms,
        }
    }

    pub fn state(&self) -> ActivateState {
        self.state
    }

    /// 请求传送到 `uid`。`known` 表示该 uid 是否在配对表里。
    pub fn request(
        &mut self,
        uid: u64,
        known: bool,
        now_ms: u64,
    ) -> Result<RequestOutcome, PortalError> {
        if !known {
            // 未知 uid：不写落点、状态不变。
            return Err(PortalError::UnknownPortal(uid));
        }
        match self.state {
            ActivateState::Pending { uid: pending_uid, .. } => {
                if pending_uid == uid {
                    Ok(RequestOutcome::Reused)
                } else {
                    Err(PortalError::Busy)
                }
            }
            ActivateState::Idle | ActivateState::Applied { .. } | ActivateState::Rejected { .. } => {
                self.state = ActivateState::Pending {
                    uid,
                    since_ms: now_ms,
                };
                Ok(RequestOutcome::Started)
            }
        }
    }

    /// 推进时钟：Pending 超时转 Rejected{TeleportTimeout}。返回本次是否超时。
    pub fn tick(&mut self, now_ms: u64) -> bool {
        if let ActivateState::Pending { uid, since_ms } = self.state {
            if now_ms.saturating_sub(since_ms) > self.timeout_ms {
                self.state = ActivateState::Rejected {
                    uid,
                    code: RejectCode::TeleportTimeout,
                };
                return true;
            }
        }
        false
    }

    /// 引擎回执：Pending → Applied（ok）或 Rejected{code}。
    pub fn complete(
        &mut self,
        uid: u64,
        ok: bool,
        code: Option<RejectCode>,
    ) -> Result<(), PortalError> {
        match self.state {
            ActivateState::Pending { uid: pending_uid, .. } if pending_uid == uid => {
                self.state = if ok {
                    ActivateState::Applied { uid }
                } else {
                    ActivateState::Rejected {
                        uid,
                        code: code.unwrap_or(RejectCode::TeleportDestinationRejected),
                    }
                };
                Ok(())
            }
            _ => Err(PortalError::InvalidTransition),
        }
    }

    /// 情形 B：插件接管传送——在 `frame_start` 里由唯一写者按落点写坐标，
    /// 并把状态机从 `Pending` 推进到 `Applied` / `Rejected`。
    ///
    /// 语义：
    /// * 只有 `Pending{uid}` 且 uid 匹配时才允许写入；否则 [`PortalError::InvalidTransition`]；
    /// * 落点查不到 / 不合理 / 后端拒绝 → `Rejected{code}`，不写坐标；
    /// * 成功写入 → `Applied{uid}`。
    ///
    /// 调用方保证来自单一 `frame_start` 线程，满足「单写者」要求。
    pub fn apply_via_writer(
        &mut self,
        uid: u64,
        current: [f32; 3],
        writer: &TeleportWriter<'_>,
        backend: &mut dyn CoordWriter,
    ) -> Result<WriteOutcome, PortalError> {
        match self.state {
            ActivateState::Pending { uid: pending_uid, .. } if pending_uid == uid => {}
            _ => return Err(PortalError::InvalidTransition),
        }
        let outcome = writer.frame_start_apply(uid, current, backend);
        if outcome.written {
            self.state = ActivateState::Applied { uid };
        } else {
            let code = match outcome.reject {
                Some(WriteReject::DestinationOutOfRange)
                | Some(WriteReject::DestinationUnavailable) => {
                    RejectCode::TeleportDestinationRejected
                }
                _ => RejectCode::UnknownPortal,
            };
            self.state = ActivateState::Rejected { uid, code };
        }
        Ok(outcome)
    }

    /// 把终态复位回 Idle，准备下一次传送。
    pub fn reset(&mut self) {
        if self.state.is_terminal() {
            self.state = ActivateState::Idle;
        }
    }

    /// 供 `event=teleport` 日志用的明细。
    pub fn log_detail(&self) -> String {
        match self.state {
            ActivateState::Idle => format!("plugin={} event=teleport state=idle", crate::PLUGIN_NAME),
            ActivateState::Pending { uid, since_ms } => format!(
                "plugin={} event=teleport state=pending uid={uid} since_ms={since_ms}",
                crate::PLUGIN_NAME
            ),
            ActivateState::Applied { uid } => format!(
                "plugin={} event=teleport state=applied uid={uid} result=ok",
                crate::PLUGIN_NAME
            ),
            ActivateState::Rejected { uid, code } => format!(
                "plugin={} event=teleport state=rejected uid={uid} code={} result=failed",
                crate::PLUGIN_NAME,
                code.as_str()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path_idle_to_applied() {
        let mut sm = TeleportStateMachine::default();
        assert_eq!(sm.state(), ActivateState::Idle);
        assert_eq!(sm.request(100, true, 0), Ok(RequestOutcome::Started));
        assert_eq!(sm.state(), ActivateState::Pending { uid: 100, since_ms: 0 });
        assert_eq!(sm.complete(100, true, None), Ok(()));
        assert_eq!(sm.state(), ActivateState::Applied { uid: 100 });
        assert!(sm.log_detail().contains("result=ok"));
        sm.reset();
        assert_eq!(sm.state(), ActivateState::Idle);
    }

    #[test]
    fn unknown_portal_writes_nothing_and_stays_idle() {
        let mut sm = TeleportStateMachine::default();
        assert_eq!(sm.request(999, false, 0), Err(PortalError::UnknownPortal(999)));
        assert_eq!(sm.state(), ActivateState::Idle, "state must not change");
    }

    #[test]
    fn repeated_same_uid_during_pending_is_reused_not_queued() {
        let mut sm = TeleportStateMachine::default();
        assert_eq!(sm.request(100, true, 0), Ok(RequestOutcome::Started));
        // 同 uid 再次请求：复用，不改变 since。
        assert_eq!(sm.request(100, true, 1000), Ok(RequestOutcome::Reused));
        assert_eq!(sm.state(), ActivateState::Pending { uid: 100, since_ms: 0 });
    }

    #[test]
    fn different_uid_during_pending_is_busy() {
        let mut sm = TeleportStateMachine::default();
        sm.request(100, true, 0).unwrap();
        assert_eq!(sm.request(200, true, 10), Err(PortalError::Busy));
        assert_eq!(sm.state(), ActivateState::Pending { uid: 100, since_ms: 0 });
    }

    #[test]
    fn pending_times_out_after_5_seconds() {
        let mut sm = TeleportStateMachine::default();
        sm.request(100, true, 0).unwrap();
        // 5 秒内不超时。
        assert!(!sm.tick(5_000));
        assert!(matches!(sm.state(), ActivateState::Pending { .. }));
        // 超过 5 秒 → Rejected{TeleportTimeout}。
        assert!(sm.tick(5_001));
        assert_eq!(
            sm.state(),
            ActivateState::Rejected { uid: 100, code: RejectCode::TeleportTimeout }
        );
        assert!(sm.log_detail().contains("code=TeleportTimeout"));
    }

    #[test]
    fn destination_rejected_transition() {
        let mut sm = TeleportStateMachine::default();
        sm.request(100, true, 0).unwrap();
        assert_eq!(
            sm.complete(100, false, Some(RejectCode::TeleportDestinationRejected)),
            Ok(())
        );
        assert_eq!(
            sm.state(),
            ActivateState::Rejected { uid: 100, code: RejectCode::TeleportDestinationRejected }
        );
    }

    #[test]
    fn default_reject_code_when_none_given() {
        let mut sm = TeleportStateMachine::default();
        sm.request(100, true, 0).unwrap();
        sm.complete(100, false, None).unwrap();
        assert_eq!(
            sm.state(),
            ActivateState::Rejected { uid: 100, code: RejectCode::TeleportDestinationRejected }
        );
    }

    #[test]
    fn invalid_transitions_are_errors() {
        let mut sm = TeleportStateMachine::default();
        // 没有 Pending 时 complete → 非法。
        assert_eq!(sm.complete(100, true, None), Err(PortalError::InvalidTransition));
        // Pending 时 complete 错的 uid → 非法。
        sm.request(100, true, 0).unwrap();
        assert_eq!(sm.complete(200, true, None), Err(PortalError::InvalidTransition));
    }

    #[test]
    fn terminal_can_start_new_request_after_reset_or_directly() {
        let mut sm = TeleportStateMachine::default();
        sm.request(100, true, 0).unwrap();
        sm.complete(100, true, None).unwrap();
        // 终态后直接发起新请求（无需 reset）也允许。
        assert_eq!(sm.request(200, true, 10), Ok(RequestOutcome::Started));
        assert_eq!(sm.state(), ActivateState::Pending { uid: 200, since_ms: 10 });
    }

    proptest::proptest! {
        /// 属性 2：未知 uid 不产生猜测。任意 uid 与任意已知性为 false 的请求，
        /// 都返回 UnknownPortal 且状态保持 Idle（不写落点、不进入 Pending）。
        #[test]
        fn prop_unknown_uid_never_writes(uid in 0u64..1_000_000, now in 0u64..1_000_000) {
            let mut sm = TeleportStateMachine::default();
            let result = sm.request(uid, false, now);
            proptest::prop_assert_eq!(result, Err(PortalError::UnknownPortal(uid)));
            proptest::prop_assert_eq!(sm.state(), ActivateState::Idle);
        }
    }

    // ---- 情形 B：状态机接入 TeleportWriter ----

    use crate::portal::parse::{PortalDefRegistry, PortalRegistry};
    use crate::portal::teleport_writer::TeleportWriter;
    use crate::sii;

    struct FakeBackend {
        accept: bool,
        writes: Vec<[f32; 3]>,
    }
    impl CoordWriter for FakeBackend {
        fn write_position(&mut self, target: [f32; 3]) -> bool {
            if self.accept {
                self.writes.push(target);
                true
            } else {
                false
            }
        }
    }

    fn registry_pair() -> (PortalRegistry, PortalDefRegistry) {
        let pairs = r#"
SiiNunit
{
company_portals_def : p {
 source_portal_uid: 100
 destination_portal_uid: 200
}
}
"#;
        let defs = r#"
SiiNunit
{
portal_def : d2 {
 item_uid: 200
 placement: (&40000000, &41200000, &c0000000) (&bf3504f1; 0, &bf3504f3, 0)
}
}
"#;
        (
            PortalRegistry::from_blocks(&sii::parse_sii(pairs)),
            PortalDefRegistry::from_blocks(&sii::parse_sii(defs)),
        )
    }

    #[test]
    fn apply_via_writer_pending_to_applied_on_success() {
        let (pairs, defs) = registry_pair();
        let writer = TeleportWriter::new(&pairs, &defs);
        let mut sm = TeleportStateMachine::default();
        sm.request(100, true, 0).unwrap();
        let mut backend = FakeBackend { accept: true, writes: Vec::new() };
        let outcome = sm
            .apply_via_writer(100, [0.0, 0.0, 0.0], &writer, &mut backend)
            .expect("pending + matching uid");
        assert!(outcome.written);
        assert_eq!(sm.state(), ActivateState::Applied { uid: 100 });
        assert_eq!(backend.writes.len(), 1);
    }

    #[test]
    fn apply_via_writer_pending_to_rejected_on_writer_refusal() {
        let (pairs, defs) = registry_pair();
        let writer = TeleportWriter::new(&pairs, &defs);
        let mut sm = TeleportStateMachine::default();
        sm.request(100, true, 0).unwrap();
        let mut backend = FakeBackend { accept: false, writes: Vec::new() };
        let outcome = sm
            .apply_via_writer(100, [0.0, 0.0, 0.0], &writer, &mut backend)
            .expect("pending + matching uid");
        assert!(!outcome.written);
        assert!(matches!(sm.state(), ActivateState::Rejected { .. }));
    }

    #[test]
    fn apply_via_writer_requires_pending_matching_uid() {
        let (pairs, defs) = registry_pair();
        let writer = TeleportWriter::new(&pairs, &defs);
        let mut sm = TeleportStateMachine::default();
        // Idle 状态直接 apply → 非法转移。
        let mut backend = FakeBackend { accept: true, writes: Vec::new() };
        assert_eq!(
            sm.apply_via_writer(100, [0.0, 0.0, 0.0], &writer, &mut backend),
            Err(PortalError::InvalidTransition)
        );
        // Pending 另一个 uid → 非法。
        sm.request(200, true, 0).unwrap();
        assert_eq!(
            sm.apply_via_writer(100, [0.0, 0.0, 0.0], &writer, &mut backend),
            Err(PortalError::InvalidTransition)
        );
        assert!(backend.writes.is_empty());
    }
}
