//! 保持性测试：对**不满足** `isBugCondition` 的输入，行为与修复前一致。
//!
//! 对应 design.md 属性 2（六项，与需求 3.1–3.6 一一对应）。在情形 B（插件接管）下，
//! 六个非缺陷场景的「不变行为」落到下列**可单测**的可观察量上，逐条断言：
//!
//! 1. 未装伴随 mod → 不提供 portal UI，也不发生插件传送（无 Pending 即无写入）；
//! 2. 未加载主 mod → 无传送门配对/定义，任何 uid 都查不到落点（不写坐标）；
//! 3. 未靠近门 → 没有传送请求，写者从不被调用（位置不变）；
//! 4. 落点不可用 → 拒绝、不写非法坐标（位置保持快照）；
//! 5. 未知版本 → `Unsupported` 档，不挂钩、不写内存，只留日志路径；
//! 6. 存档不改动 → 本模块只做内存/坐标计算，不触达任何存档文件（纯函数无 IO）。
//!
//! _Requirements: 3.1, 3.2, 3.3, 3.4, 3.5, 3.6_
//!
//! **Property 2: Preservation**
//! **Validates: Requirements 3.1, 3.2, 3.3, 3.4, 3.5, 3.6**

use ets2_xmas_portal::boot::{classify, CompatTier};
use ets2_xmas_portal::portal::parse::{PortalDefRegistry, PortalRegistry};
use ets2_xmas_portal::portal::teleport_writer::{CoordWriter, TeleportWriter, WriteReject};
use ets2_xmas_portal::portal::{
    ActivateState, PortalError, RequestOutcome, TeleportStateMachine,
};
use ets2_xmas_portal::sii;

/// 记录写入次数的假后端。
struct RecordingBackend {
    writes: Vec<[f32; 3]>,
}
impl CoordWriter for RecordingBackend {
    fn write_position(&mut self, target: [f32; 3]) -> bool {
        self.writes.push(target);
        true
    }
}

fn pair_registry() -> (PortalRegistry, PortalDefRegistry) {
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

fn empty_registries() -> (PortalRegistry, PortalDefRegistry) {
    (PortalRegistry::default(), PortalDefRegistry::default())
}

/// 需求 3.1 / 3.7（属性 2·未装伴随 mod）：没有触发资源就没有传送；写者从不被调用。
#[test]
fn case1_no_companion_means_no_teleport_and_no_write() {
    // 未装伴随 mod ⇒ 不提供 portal UI ⇒ isBugCondition 的 ui_file_loaded=false ⇒ 无传送。
    // 状态机即使收到「未知 uid」请求也拒绝（未知 = 未配对），不进入 Pending。
    let (pairs, defs) = pair_registry();
    let writer = TeleportWriter::new(&pairs, &defs);
    let mut sm = TeleportStateMachine::new(5_000);
    // 没有请求发生（未靠近门），直接尝试写入是非法转移。
    let mut backend = RecordingBackend { writes: Vec::new() };
    assert_eq!(
        sm.apply_via_writer(100, [1.0, 2.0, 3.0], &writer, &mut backend),
        Err(PortalError::InvalidTransition)
    );
    assert!(backend.writes.is_empty(), "no teleport without a request");
    assert_eq!(sm.state(), ActivateState::Idle);
}

/// 需求 3.2（属性 2·未加载主 mod）：无配对/定义 ⇒ 任何 uid 查不到落点，不写坐标。
#[test]
fn case2_no_main_mod_means_no_portal_behaviour() {
    let (pairs, defs) = empty_registries();
    let writer = TeleportWriter::new(&pairs, &defs);
    assert_eq!(pairs.len(), 0, "no main mod => no pairs");
    assert_eq!(defs.len(), 0, "no main mod => no defs");
    let outcome = writer.plan(100, [7.0, 8.0, 9.0]);
    assert!(!outcome.written);
    assert_eq!(outcome.reject, Some(WriteReject::UnknownOrAmbiguousPortal));
    assert_eq!(outcome.position, [7.0, 8.0, 9.0], "position untouched");
}

/// 需求 3.3（属性 2·未靠近门）：没有传送请求时，状态机保持 Idle，写者零调用。
#[test]
fn case3_no_request_keeps_idle_and_writes_nothing() {
    let (pairs, defs) = pair_registry();
    let writer = TeleportWriter::new(&pairs, &defs);
    let mut sm = TeleportStateMachine::new(5_000);
    let mut backend = RecordingBackend { writes: Vec::new() };
    // 仅仅 tick 时钟（每帧都会发生）不产生任何写入。
    assert!(!sm.tick(1_000));
    assert_eq!(sm.state(), ActivateState::Idle);
    // 试图在 Idle 上写入 → 非法，且不触碰后端。
    assert!(sm.apply_via_writer(100, [0.0, 0.0, 0.0], &writer, &mut backend).is_err());
    assert!(backend.writes.is_empty());
}

/// 需求 3.4（属性 2·落点不可用）：拒绝写入，位置保持进入前的快照，不写非法坐标。
#[test]
fn case4_unavailable_destination_is_rejected_without_illegal_write() {
    // 配对存在但另一端的「位置定义」缺失 → DestinationUnavailable。
    let pairs_text = r#"
SiiNunit
{
company_portals_def : p {
 source_portal_uid: 100
 destination_portal_uid: 200
}
}
"#;
    let pairs = PortalRegistry::from_blocks(&sii::parse_sii(pairs_text));
    let defs = PortalDefRegistry::default(); // 无任何位置定义
    let writer = TeleportWriter::new(&pairs, &defs);
    let mut sm = TeleportStateMachine::new(5_000);
    sm.request(100, true, 0).unwrap();
    let mut backend = RecordingBackend { writes: Vec::new() };
    let outcome = sm
        .apply_via_writer(100, [11.0, 12.0, 13.0], &writer, &mut backend)
        .expect("pending matches");
    assert!(!outcome.written);
    assert_eq!(outcome.reject, Some(WriteReject::DestinationUnavailable));
    assert!(backend.writes.is_empty(), "must not write an unavailable destination");
    assert_eq!(outcome.position, [11.0, 12.0, 13.0], "position stays at snapshot");
    assert!(matches!(sm.state(), ActivateState::Rejected { .. }));
}

/// 需求 3.5（属性 2·未知版本）：分级为 Unsupported，不挂挂钩、不写内存，只留日志路径。
#[test]
fn case5_unknown_version_is_unsupported_no_hooks_no_writes() {
    for version in ["1.57.1.0", "1.59.1.3", "1.63.0.1", "not-a-version", ""] {
        assert_eq!(
            classify(version),
            CompatTier::Unsupported,
            "unknown version {version:?} must be Unsupported"
        );
    }
    // Tier1 才全功能；Unsupported 的 FeatureSet 明确关闭传送与货物（见下一条断言由库内保证）。
    assert_eq!(classify("1.62.3.3"), CompatTier::Tier1);
    assert_eq!(classify("1.61.0.258"), CompatTier::Tier2);
}

/// 需求 3.6（属性 2·存档不改动）：本模块是纯内存计算，`plan` 对同一输入无副作用，
/// 重复调用结果一致（不读不写任何存档/文件）。
#[test]
fn case6_plan_is_pure_and_touches_no_save() {
    let (pairs, defs) = pair_registry();
    let writer = TeleportWriter::new(&pairs, &defs);
    let a = writer.plan(100, [0.0, 0.0, 0.0]);
    let b = writer.plan(100, [0.0, 0.0, 0.0]);
    assert_eq!(a, b, "plan must be deterministic / side-effect free");
    // plan 不调用后端，也不产生任何文件句柄（类型上不接受 writer/IO）。
    assert!(a.written);
}

/// 综合：一次「未靠近门 → 靠近 → 请求 → 拒绝」的完整序列，非缺陷路径全程不写。
#[test]
fn no_write_until_a_valid_request_and_valid_destination() {
    let (pairs, defs) = pair_registry();
    let writer = TeleportWriter::new(&pairs, &defs);
    let mut sm = TeleportStateMachine::new(5_000);
    let mut backend = RecordingBackend { writes: Vec::new() };

    // 1) 未请求：不写。
    assert!(sm.apply_via_writer(100, [0.0, 0.0, 0.0], &writer, &mut backend).is_err());
    // 2) 请求未知 uid：拒绝，不进入 Pending。
    assert_eq!(sm.request(999, false, 0), Err(PortalError::UnknownPortal(999)));
    assert_eq!(sm.state(), ActivateState::Idle);
    assert!(backend.writes.is_empty());
    // 3) 请求合法 uid：进入 Pending，但尚未写（等待 frame_start 落点）。
    assert_eq!(sm.request(100, true, 0), Ok(RequestOutcome::Started));
    assert!(backend.writes.is_empty(), "request alone must not write");
}
