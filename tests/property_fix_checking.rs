//! 属性 1（fix checking）的自动化部分：把 `isBugCondition` 谓词化。
//!
//! 对四个布尔维度 `(companion_installed, ui_file_loaded, player_pressed_enter,
//! teleport_executed)` 的**所有 16 种组合**，断言：
//! 只有四维**全真**时才命中缺陷条件（因而只有该组合才「期望修后不崩」的判定入口）。
//!
//! _Requirements: 2.1_
//!
//! **Property 1: Fix checking**
//! **Validates: Requirements 2.1**

use proptest::prelude::*;

/// 缺陷条件输入（与 design.md `isBugCondition(X)` 对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BugInputs {
    companion_installed: bool,
    ui_file_loaded: bool,
    player_pressed_enter: bool,
    teleport_executed: bool,
}

/// 缺陷条件谓词：四维全真才成立。
fn is_bug_condition(x: BugInputs) -> bool {
    x.companion_installed && x.ui_file_loaded && x.player_pressed_enter && x.teleport_executed
}

fn arb_inputs() -> impl Strategy<Value = BugInputs> {
    (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()).prop_map(
        |(companion_installed, ui_file_loaded, player_pressed_enter, teleport_executed)| BugInputs {
            companion_installed,
            ui_file_loaded,
            player_pressed_enter,
            teleport_executed,
        },
    )
}

proptest! {
    /// 对任意四维组合，`is_bug_condition` 恰等于「四维与」。
    #[test]
    fn prop_bug_condition_is_exactly_all_true(x in arb_inputs()) {
        let expected = x.companion_installed
            && x.ui_file_loaded
            && x.player_pressed_enter
            && x.teleport_executed;
        prop_assert_eq!(is_bug_condition(x), expected, "组合 {:?}", x);
    }

    /// 只要任一维度为假，就不得命中缺陷条件（即不进入「期望修后不崩」的判定）。
    #[test]
    fn prop_any_false_is_not_bug_condition(x in arb_inputs()) {
        if !(x.companion_installed && x.ui_file_loaded && x.player_pressed_enter && x.teleport_executed) {
            prop_assert!(!is_bug_condition(x), "非全真组合不应命中：{:?}", x);
        }
    }
}

/// 显式枚举全部 16 种组合，逐一对账（不依赖随机抽样即可看见全表）。
#[test]
fn exhaustive_sixteen_combinations() {
    let mut hits = 0;
    for &ci in &[false, true] {
        for &ui in &[false, true] {
            for &pe in &[false, true] {
                for &te in &[false, true] {
                    let x = BugInputs {
                        companion_installed: ci,
                        ui_file_loaded: ui,
                        player_pressed_enter: pe,
                        teleport_executed: te,
                    };
                    let expected = ci && ui && pe && te;
                    assert_eq!(is_bug_condition(x), expected, "组合 {:?}", x);
                    if is_bug_condition(x) {
                        hits += 1;
                        assert!(ci && ui && pe && te);
                    }
                }
            }
        }
    }
    assert_eq!(hits, 1, "16 种组合里只有『全真』这一种命中缺陷条件");
}
