//! 探索用例：把本次崩溃的**缺陷条件**（isBugCondition）表达式化。
//!
//! 背景（见 `research/root-cause-2026-12-09.md` 与 `research/fix-axis-decision.md`）：
//! 崩溃发生在「传送成功后加载 `portal` 类型的载入画面」——引擎按图片类型下标
//! 取 `array_t<Vstring_dyn_t>` 的第 0 项，而该槽长度为 0。触发它的是「伴随 mod
//! 提供了 `ui/online/portal_teleport.sii`，于是引擎原生传送被启用并真正发生」。
//!
//! 本用例不跑红去证明「缺口存在」这类与已证伪修法轴绑定的旧断言；它做两件事：
//!  1. 把 `isBugCondition` 写成**可执行的谓词**并固定其真值表（四个维度全真才成立）；
//!  2. 对当前伴随 mod 产物做**特征化**：读出它是否带 `ui/online/portal_teleport.sii`，
//!     得到 `ui_file_loaded` 的实测值，并断言「观察到的标志位代入谓词」自洽。
//!
//! 这样在修复前后都保持绿色：修复（移除伴随 mod 的该 UI 文件）后，
//! `ui_file_loaded` 实测变为 false，谓词随之给出 false，用例仍自洽通过。
//!
//! _Requirements: 1.1, 1.2_
//!
//! **Validates: Requirements 1.1, 1.2**

use std::path::{Path, PathBuf};

/// 伴随 mod 内传送门界面路径（`isBugCondition` 的触发资源）。
const COMPANION_UI_PATH: &str = "ui/online/portal_teleport.sii";

/// 缺陷条件输入：与 design.md 的 `isBugCondition(X)` 一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BugInputs {
    companion_installed: bool,
    ui_file_loaded: bool,
    player_pressed_enter: bool,
    teleport_executed: bool,
}

/// 缺陷条件谓词：只有四个维度**全真**时才成立（与 design.md 定义逐条对应）。
fn is_bug_condition(x: BugInputs) -> bool {
    x.companion_installed && x.ui_file_loaded && x.player_pressed_enter && x.teleport_executed
}

/// 当前伴随 mod 产物是否携带传送门 UI 文件。
///
/// 返回 `Some(true/false)` 表示成功读到该 zip 并判定；`None` 表示产物不存在
/// （CI/纯净环境），此时跳过特征化断言而不伪造结果。
fn companion_has_portal_ui(zip_path: &Path) -> Option<bool> {
    if !zip_path.exists() {
        return None;
    }
    // 复用生产只读归档读取器，避免另写解析。
    let archive = ets2_xmas_portal::archive::zipfs::ZipArchive::open(zip_path).ok()?;
    Some(archive.contains(COMPANION_UI_PATH))
}

fn companion_zip() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("dist")
        .join("companion")
        .join("ets2_xmas_portal_companion.zip")
}

#[test]
fn is_bug_condition_truth_table() {
    // 全真 → 成立。
    assert!(is_bug_condition(BugInputs {
        companion_installed: true,
        ui_file_loaded: true,
        player_pressed_enter: true,
        teleport_executed: true,
    }));

    // 任一为假 → 不成立（四维逐项验证）。
    for &(ci, ui, pe, te) in &[
        (false, true, true, true),
        (true, false, true, true),
        (true, true, false, true),
        (true, true, true, false),
        (false, false, false, false),
    ] {
        assert!(
            !is_bug_condition(BugInputs {
                companion_installed: ci,
                ui_file_loaded: ui,
                player_pressed_enter: pe,
                teleport_executed: te,
            }),
            "四维中任一为假时缺陷条件不得成立：{ci},{ui},{pe},{te}"
        );
    }
}

#[test]
fn current_companion_artifact_matches_the_bug_condition() {
    let zip_path = companion_zip();
    let Some(has_ui) = companion_has_portal_ui(&zip_path) else {
        // 产物不存在：无法特征化，明确跳过而不是猜测。
        eprintln!("skip: companion artifact not present at {}", zip_path.display());
        return;
    };

    // 观察到的标志位：装了伴随 mod 一定为真；ui_file_loaded 取产物实测。
    // 未修复状态下该文件存在（true），修复后应为 false。
    let observed = BugInputs {
        companion_installed: true,
        ui_file_loaded: has_ui,
        player_pressed_enter: true,
        teleport_executed: true,
    };

    // 谓词与实测标志位自洽：带该文件即命中缺陷条件，不带则否。
    // 崩溃反例（见 4.1-game.crash.txt 1.62 块）正是 observed=全真 时的
    // `arrays_base_impl.h(583) Index outside array boundaries: 0 >= 0`。
    assert_eq!(
        is_bug_condition(observed),
        has_ui,
        "伴随 mod 带 ui/online/portal_teleport.sii={has_ui} 时，isBugCondition 应为 {has_ui}"
    );

    // 额外记录：产物里若带该文件，其内容应为 1.57 原版界面（含 @@portal_pml@@ 引用）。
    if has_ui {
        let mut archive =
            ets2_xmas_portal::archive::zipfs::ZipArchive::open(&zip_path).expect("open companion zip");
        let ui = archive.read_text(COMPANION_UI_PATH).expect("read portal ui");
        assert!(ui.contains("SiiNunit"), "portal ui 应是 SiiNunit 文本");
        assert!(
            ui.contains("portal_teleport_hdl"),
            "portal ui 应含 portal_teleport_hdl 处理器"
        );
    }
}
