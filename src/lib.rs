//! `ets2_xmas_portal` —— Euro Truck Simulator 2 圣诞地图传送门与离线货运插件。
//!
//! 本 crate 编成 SCS 原生插件动态库（`cdylib`，产物 `ets2_xmas_portal.dll`），由
//! 游戏引擎在启动时从 `bin\win_x64\plugins` 加载。
//!
//! # ABI 来源（不猜结构体布局）
//!
//! 结构体与函数签名逐项对齐 SCS SDK 头文件（本地构建时缓存于工作区，不参与构建），
//! 该缓存源自
//! <https://github.com/RenCloud/scs-sdk-plugin> 的 `scs_sdk/include/`，即 SCS 官方
//! SDK 的插件实现，只作对齐参考、不参与构建：
//!
//! * `scssdk.h`
//!   - `scs_result_t = scs_s32_t`；`SCS_RESULT_ok=0`、`SCS_RESULT_unsupported=-1`、
//!     `SCS_RESULT_generic_error=-7`；
//!   - `SCS_MAKE_VERSION(major, minor) = (major << 16) | minor`；
//!   - `scs_sdk_init_params_v100_t`：x64 下 `game_name`、`game_id`、`game_version`
//!     (+4 字节显式 padding)、`log` 函数指针，`scs_check_size(..., 16, 32)`；
//!   - `SCSAPI_*` 使用 `__stdcall`，对应 Rust 的 `extern "system"`。
//! * `scssdk_telemetry.h`
//!   - `scs_telemetry_init(version, params)` 返回 `scs_result_t`；
//!   - `scs_telemetry_shutdown(void)`；
//!   - `scs_telemetry_init_params_v100_t`：`common`（32 字节）+ 4 个函数指针
//!     （`register_for_event`、`unregister_from_event`、`register_for_channel`、
//!     `unregister_for_channel`），`scs_check_size(..., 32, 64)`；1.01 是它的 typedef。
//! * `scssdk_telemetry_event.h`
//!   - `SCS_TELEMETRY_EVENT_frame_start = 1`；
//!   - 事件回调 `void (__stdcall *)(scs_event_t, const void *event_info, scs_context_t)`。
//!
//! 本任务只建立最小可用入口：SDK 版本校验、引擎日志与插件日志各写一行（含插件名）、
//! `frame_start` 占位回调（后续单写者调度会消费）、以及卸载路径。版本分级、探测、
//! 传送、货物等能力随后续任务加入。

pub const PLUGIN_NAME: &str = "ets2_xmas_portal";
pub const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const EXPECTED_GAME_VERSION: &str = "1.62.3.3";

pub mod journal;

pub mod archive;

pub mod assets;

pub mod paths;

pub mod boot;

pub mod compat;

pub mod data;

pub mod data_model;

pub mod events;

pub mod hash_sha256;

pub mod portal;

pub mod probe;

pub mod sched;

pub mod sii;

use journal::Journal;
use std::ffi::{c_char, c_void, CStr, CString};
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HMODULE};
use windows::Win32::System::LibraryLoader::{
    DisableThreadLibraryCalls, GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW,
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};

use crate::portal::hook::{Hook, InProcessSlot};
use crate::portal::code_patch::{
    apply_skip_assert, patch_log_detail, remove_skip_assert, InProcessCode,
};
use crate::probe::anchor::{AnchorSet, TrustedAddresses};
use crate::probe::image::ModuleImage;
use crate::sched::Scheduler;

// ---------------------------------------------------------------------------
// SCS SDK ABI 常量（来源见文件头注释）。
// ---------------------------------------------------------------------------

/// `SCS_MAKE_VERSION(1, 0)`。
const SCS_TELEMETRY_VERSION_1_00: u32 = 1 << 16;
/// `SCS_MAKE_VERSION(1, 1)`。
const SCS_TELEMETRY_VERSION_1_01: u32 = (1 << 16) | 1;

const SCS_RESULT_OK: i32 = 0;
const SCS_RESULT_UNSUPPORTED: i32 = -1;
const SCS_RESULT_GENERIC_ERROR: i32 = -7;

const SCS_TELEMETRY_EVENT_FRAME_START: u32 = 1;
const SCS_LOG_TYPE_MESSAGE: i32 = 0;

/// `winnt.h`：`#define DLL_PROCESS_ATTACH 1`。
const DLL_PROCESS_ATTACH: u32 = 1;

// ---------------------------------------------------------------------------
// SCS SDK 结构体与函数指针（逐字段对齐头文件）。
// ---------------------------------------------------------------------------

/// `scs_log_t`：`void (__stdcall *)(scs_log_type_t, const char *)`。
type ScsLogFn = unsafe extern "system" fn(i32, *const c_char);

/// `scs_telemetry_event_callback_t`：
/// `void (__stdcall *)(scs_event_t, const void *event_info, scs_context_t)`。
type ScsEventCallbackFn = unsafe extern "system" fn(u32, *const c_void, *mut c_void);

/// `scs_telemetry_register_for_event_t`：
/// `scs_result_t (__stdcall *)(scs_event_t, callback, context)`。
type ScsRegisterForEventFn =
    unsafe extern "system" fn(u32, Option<ScsEventCallbackFn>, *mut c_void) -> i32;

/// `scs_telemetry_unregister_from_event_t`：`scs_result_t (__stdcall *)(scs_event_t)`。
type ScsUnregisterFromEventFn = unsafe extern "system" fn(u32) -> i32;

/// `scs_sdk_init_params_v100_t`（x64 大小 32）。
#[repr(C)]
pub struct ScsSdkInitParamsV100 {
    /// UTF-8 游戏名（非 NULL）。
    game_name: *const c_char,
    /// UTF-8 游戏标识（如 `eut2`，非 NULL）。
    game_id: *const c_char,
    /// 游戏侧遥测 API 版本（非补丁号）。
    game_version: u32,
    /// x64 显式 padding（头文件里就是 `_padding`）。
    _padding: u32,
    /// 引擎日志函数（非 NULL）。
    log: Option<ScsLogFn>,
}

/// `scs_telemetry_init_params_v100_t`（x64 大小 64；1.01 是它的 typedef）。
#[repr(C)]
pub struct ScsTelemetryInitParamsV100 {
    common: ScsSdkInitParamsV100,
    register_for_event: Option<ScsRegisterForEventFn>,
    unregister_from_event: Option<ScsUnregisterFromEventFn>,
    /// 本任务不使用；保留原始指针以维持布局。
    _register_for_channel: *const c_void,
    /// 本任务不使用；保留原始指针以维持布局。
    _unregister_from_channel: *const c_void,
}

// 复刻头文件 scs_check_size 的编译期断言（x64）。
const _: () = {
    assert!(std::mem::size_of::<ScsSdkInitParamsV100>() == 32);
    assert!(std::mem::offset_of!(ScsSdkInitParamsV100, game_version) == 16);
    assert!(std::mem::offset_of!(ScsSdkInitParamsV100, log) == 24);
};

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<ScsTelemetryInitParamsV100>() == 64);
    assert!(std::mem::offset_of!(ScsTelemetryInitParamsV100, register_for_event) == 32);
    assert!(std::mem::offset_of!(ScsTelemetryInitParamsV100, unregister_from_event) == 40);
    assert!(std::mem::offset_of!(ScsTelemetryInitParamsV100, _register_for_channel) == 48);
    assert!(std::mem::offset_of!(ScsTelemetryInitParamsV100, _unregister_from_channel) == 56);
};

// ---------------------------------------------------------------------------
// 进程内插件状态。
// ---------------------------------------------------------------------------

/// 初始化成功后才写入的状态；`shutdown` 取走它，因此不会重复注销。
struct TelemetryState {
    telemetry_version: u32,
    unregister_from_event: Option<ScsUnregisterFromEventFn>,
    engine_log: Option<ScsLogFn>,
}

/// 插件全局状态。`Mutex<Option<_>>` 同时充当「是否已初始化」的标记。
static STATE: Mutex<Option<TelemetryState>> = Mutex::new(None);

/// 运行期能力装配结果，由 `init_impl` 写入、`frame_start`/`shutdown` 消费。
struct RuntimeWiring {
    scheduler: Scheduler,
    hooks: Vec<Hook>,
    /// 「跳过 portal 载入画面越界断言」补丁是否由本插件打上；shutdown 时据此还原。
    assert_patch_applied: bool,
}

/// 传送能力的最终状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalStatus {
    Enabled,
    Degraded,
}

impl PortalStatus {
    fn as_str(self) -> &'static str {
        match self {
            PortalStatus::Enabled => "enabled",
            PortalStatus::Degraded => "degraded",
        }
    }
}

/// 货物能力的最终状态。
///
/// 自货物功能分离为独立 crate `ets2_xmas_cargo` 后，本插件不再装配货物能力，
/// 这里只保留状态枚举用于日志字段的形状（恒为 [`CargoStatus::Separated`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CargoStatus {
    /// 货物能力已分离到独立 crate，本插件不再承载。
    Separated,
}

impl CargoStatus {
    fn as_str(self) -> &'static str {
        match self {
            CargoStatus::Separated => "separated",
        }
    }
}

/// 装配好的运行期状态；`Mutex<Option<_>>` 同时充当「是否已装配」的标记。
static RUNTIME: Mutex<Option<RuntimeWiring>> = Mutex::new(None);

/// 已收到的 `frame_start` 回调次数；本任务只用来证明回调通路。
static FRAME_COUNT: AtomicU64 = AtomicU64::new(0);

/// 卸载标志；供后续单写者调度与覆盖层轮询。
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------------------
// 导出入口。
// ---------------------------------------------------------------------------

/// 动态库入口：只做 `DisableThreadLibraryCalls`，不启动线程、不写日志。
///
/// # Safety
///
/// 由 Windows 加载器调用；`module` 是本 DLL 的 HMODULE，`_reserved` 未使用。
#[no_mangle]
pub extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        // SAFETY: module 是加载器传入的本模块句柄；禁用线程 attach/detach 通知是本
        // 插件唯一需要的 DllMain 行为。
        unsafe {
            let _ = DisableThreadLibraryCalls(module);
        }
    }
    BOOL(1)
}

/// SCS 遥测初始化入口。
///
/// 返回 `scs_result_t`（i32）：`0` = ok，不支持的 API 版本返回 `-1` 让引擎回退。
/// panic 不会穿过 FFI 边界。
///
/// # Safety
///
/// `params` 必须指向引擎为 `version` 提供的 `scs_telemetry_init_params_v100_t`
/// （或 1.01 的等价 typedef）。仅在使用受支持版本时才解引用。
#[no_mangle]
pub unsafe extern "system" fn scs_telemetry_init(
    version: u32,
    params: *const ScsTelemetryInitParamsV100,
) -> i32 {
    match catch_unwind(AssertUnwindSafe(|| init_impl(version, params))) {
        Ok(result) => result,
        Err(_) => {
            log_line(
                "init",
                &format!(
                    "plugin={PLUGIN_NAME} plugin_version={PLUGIN_VERSION} state=panicked result=generic_error"
                ),
            );
            // 崩溃兜底：flush 后再返回，保证最后一行不丢。
            if let Some(path) = plugin_log_path() {
                let _ = Journal::new(path, journal::LOG_MAX_BYTES).flush();
            }
            SCS_RESULT_GENERIC_ERROR
        }
    }
}

/// SCS 遥测卸载入口。即使初始化失败（`STATE` 为空）也必须安全；panic 不外泄。
#[no_mangle]
pub extern "system" fn scs_telemetry_shutdown() {
    let _ = catch_unwind(AssertUnwindSafe(shutdown_impl));
}

// ---------------------------------------------------------------------------
// 入口实现。
// ---------------------------------------------------------------------------

fn is_supported_telemetry_version(version: u32) -> bool {
    version == SCS_TELEMETRY_VERSION_1_00 || version == SCS_TELEMETRY_VERSION_1_01
}

fn format_scs_version(version: u32) -> String {
    format!("{}.{}", (version >> 16) & 0xffff, version & 0xffff)
}

fn init_impl(version: u32, params: *const ScsTelemetryInitParamsV100) -> i32 {
    SHUTDOWN_REQUESTED.store(false, Ordering::SeqCst);

    if !is_supported_telemetry_version(version) {
        log_line(
            "init",
            &format!(
                "plugin={PLUGIN_NAME} plugin_version={PLUGIN_VERSION} \
                 telemetry_api={} (0x{version:08X}) supported=1.00,1.01 result=unsupported",
                format_scs_version(version)
            ),
        );
        return SCS_RESULT_UNSUPPORTED;
    }

    if params.is_null() {
        log_line(
            "init",
            &format!(
                "plugin={PLUGIN_NAME} plugin_version={PLUGIN_VERSION} \
                 telemetry_api={} result=generic_error reason=null_init_params",
                format_scs_version(version)
            ),
        );
        return SCS_RESULT_GENERIC_ERROR;
    }

    // SAFETY: 版本已确认是 1.00/1.01，引擎传入的是对应版本的初始化结构体。
    let params = unsafe { &*params };
    // SAFETY: SDK 保证 game_name/game_id 是有效的 NUL 结尾字符串。
    let game_name = unsafe { read_scs_string(params.common.game_name) };
    // SAFETY: 同上。
    let game_id = unsafe { read_scs_string(params.common.game_id) };
    let game_api_version = format_scs_version(params.common.game_version);

    let dll_dir = current_module_dir()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let log_path = plugin_log_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "unknown".to_string());

    // frame_start 占位回调：后续单写者调度会在这里 pump。注册失败不阻止加载，
    // 只记错误码。
    let mut frame_registration = String::from("unavailable");
    if let Some(register_for_event) = params.register_for_event {
        // SAFETY: 签名与头文件 scs_telemetry_register_for_event_t 一致；上下文为 NULL。
        let code = unsafe {
            register_for_event(
                SCS_TELEMETRY_EVENT_FRAME_START,
                Some(frame_start_callback),
                std::ptr::null_mut(),
            )
        };
        frame_registration = format!("code={code}");
        if code != SCS_RESULT_OK {
            log_line(
                "init",
                &format!(
                    "plugin={PLUGIN_NAME} event=frame_start registration=failed code={code} result=warning"
                ),
            );
        }
    }

    log_line(
        "plugin",
        &format!(
            "plugin={PLUGIN_NAME} plugin_version={PLUGIN_VERSION} dll_dir={dll_dir} log={log_path} \
             expected_game_version={EXPECTED_GAME_VERSION}"
        ),
    );

    // 版本探测与分级：读 game.log.txt 的 `init ver.` 行，分级并写 event=plugin 证据行。
    // 读不到版本时按未知处理，分级为 Unsupported（安全退出、不装能力）。
    let detected_patch = detect_game_patch().unwrap_or_else(|| "unknown".to_string());
    let boot_plan = if let Some(path) = plugin_log_path() {
        boot::log_boot_decision(&journal::Journal::new(path, journal::LOG_MAX_BYTES), &detected_patch)
    } else {
        boot::plan_for(&detected_patch)
    };

    log_line(
        "init",
        &format!(
            "plugin={PLUGIN_NAME} plugin_version={PLUGIN_VERSION} \
             telemetry_api={} game_id={game_id} game_name={game_name:?} \
             game_api_version={game_api_version} frame_callback={frame_registration} \
             compat={} portal={} cargo={} state=initialized result=ok",
            format_scs_version(version),
            boot_plan.tier.as_str(),
            boot_plan.features.portal,
            boot_plan.features.cargo
        ),
    );

    // 能力装配：按设计顺序逐项执行。任何一步失败都记日志、不 panic，继续后续步骤；
    // 不可信锚点绝不写内存（fail-closed）。
    let mut runtime = RuntimeWiring {
        // 8) 先构造调度器；前面任一步失败也不影响它。
        scheduler: Scheduler::new(),
        hooks: Vec::new(),
        assert_patch_applied: false,
    };

    // 1) 运行时数据目录：<DLL 目录>\ets2_xmas_portal\data。
    let data_dir = paths::plugin_data_dir();
    log_line(
        "plugin",
        &format!(
            "plugin={PLUGIN_NAME} event=data_dir data_dir={} result={}",
            data_dir
                .as_ref()
                .map(|d| d.display().to_string())
                .unwrap_or_else(|| "missing".to_string()),
            if data_dir.is_some() { "ok" } else { "missing" }
        ),
    );

    // 2) 加载并校验自带数据；缺失即把传送能力降级（不 panic）。
    //    货物数据（cargo-index.json）已随能力分离到 ets2_xmas_cargo，本插件不再加载。
    //    界面字节来自本机自备资产（build.rs 可选嵌入）；未准备时该能力降级为
    //    Unavailable，由 UiProvider 记录，不在这里伪造空字节。
    let embedded_ui = portal::ui::embedded_portal_teleport().map(<[u8]>::to_vec);
    if embedded_ui.is_none() {
        log_line(
            "plugin",
            &format!(
                "plugin={PLUGIN_NAME} event=assets_embedded result=missing missing={} hint=see docs/ASSETS.md",
                crate::assets::missing().join(",")
            ),
        );
    }
    let _loaded = match data::contract::load_from_plugin_data_dir(|path| {
        if path == portal::ui::UI_PATH {
            embedded_ui.clone()
        } else {
            None
        }
    }) {
        Ok((portal_map, _ui)) => {
            log_line(
                "plugin",
                &format!(
                    "plugin={PLUGIN_NAME} event=data_loaded portal_pairs={} result=ok",
                    portal_map.pairs.len()
                ),
            );
            Some(portal_map)
        }
        Err(error) => {
            log_line(
                "plugin",
                &format!(
                    "plugin={PLUGIN_NAME} event=data_load result=failed reason=DataDirMissing error={error}"
                ),
            );
            None
        }
    };

    // 3) 带可信度闸门解析锚点：.rdata 等不可写地址被置 None 并记 AnchorUnresolved。
    let anchors = resolve_anchors_gated();
    for detail in anchors.unresolved_log_details() {
        log_line("anchor", &detail);
    }

    // 4/5) 传送：档位允许且两个锚点都可信才 hook::install；否则 degraded（fail-closed）。
    let portal_decision = portal_wiring_decision(&boot_plan, &anchors);
    let store = InProcessSlot;
    let installed_hooks = install_portal_hooks(&portal_decision, |name, slot| {
        match crate::portal::hook::install(&store, name, slot, slot.0) {
            Ok(hook) => {
                log_line("anchor", &crate::portal::hook::installed_log_detail(&hook));
                Some(hook)
            }
            Err(error) => {
                log_line(
                    "anchor",
                    &format!(
                        "plugin={PLUGIN_NAME} event=anchor anchor={name} action=hook_install result=failed reason={error}"
                    ),
                );
                None
            }
        }
    });
    let portal_status = if installed_hooks.len() == 2 {
        PortalStatus::Enabled
    } else {
        PortalStatus::Degraded
    };
    runtime.hooks.extend(installed_hooks);
    if portal_status == PortalStatus::Degraded {
        log_line(
            "anchor",
            &format!(
                "plugin={PLUGIN_NAME} event=anchor portal=degraded reason=AnchorUnresolved result=degraded"
            ),
        );
    }

    // 6/7) 货物：已分离到独立 crate `ets2_xmas_cargo`，本插件不再装配。
    //      日志保留 `cargo=` 字段形状，值恒为 `separated`，便于既有排错脚本不炸。
    let cargo_status = CargoStatus::Separated;
    log_line(
        "cargo",
        &format!(
            "plugin={PLUGIN_NAME} event=cargo cargo={} result=separated",
            cargo_status.as_str()
        ),
    );

    // 汇总行：记录实际装上的能力。
    log_line(
        "plugin",
        &format!(
            "plugin={PLUGIN_NAME} event=plugin_wiring game_patch={detected_patch} compat={} \
             portal={} cargo={} hooks={} result=ok",
            boot_plan.tier.as_str(),
            portal_status.as_str(),
            cargo_status.as_str(),
            runtime.hooks.len()
        ),
    );

    // 9) 消除 portal 载入画面空表越界崩溃：对 eurotrucks2.exe 打「跳过断言」补丁。
    //    顺序很关键：**先**安装新 runtime 并拆掉旧 runtime（旧 runtime 若拥有补丁会在此还原），
    //    **再**打补丁 —— 否则重复 init 时旧 runtime 的 teardown 会把刚打上的补丁又撤掉。
    //    只在 Tier1/Tier2（传送启用）且主模块地址可知时执行；字节指纹不符即 fail-closed 不写。

    let wiring = runtime;

    // 引擎日志（写进游戏自己的 game.log.txt）：必须出现插件名，供用户确认加载。
    if let Some(log_fn) = params.common.log {
        engine_log(
            log_fn,
            &format!(
                "init ok plugin_version={PLUGIN_VERSION} telemetry_api={} game_id={game_id}",
                format_scs_version(version)
            ),
        );
    }

    // 重复初始化时保留旧状态并覆盖，避免泄漏已注册的回调。
    let previous = {
        let mut guard = STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.replace(TelemetryState {
            telemetry_version: version,
            unregister_from_event: params.unregister_from_event,
            engine_log: params.common.log,
        })
    };
    if let Some(previous) = previous {
        unregister_frame_start(&previous);
    }

    // 安装运行期装配结果（重复初始化时先卸掉旧的挂钩，避免重复）。
    // 注意：旧 runtime 的 teardown 会还原它拥有的补丁，因此**必须**在这次 teardown 之后
    // 再打补丁，否则刚打上的补丁会被撤掉。
    let previous_runtime = {
        let mut guard = RUNTIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.replace(wiring)
    };
    if let Some(previous_runtime) = previous_runtime {
        teardown_runtime(previous_runtime);
    }

    // 打补丁（在旧 runtime 拆除之后）。只有「原本原始字节、由本次写入」才算本会话拥有，
    // shutdown 时据此还原；原本已是补丁（AlreadyPatched）说明别的写者负责，不抢。
    if boot_plan.features.portal {
        if let Some(main_base) = main_module_base() {
            let mut patcher = InProcessCode;
            let outcome = apply_skip_assert(main_base, &mut patcher);
            log_line("patch", &patch_log_detail(outcome, main_base));
            let owned = matches!(outcome, crate::portal::code_patch::PatchOutcome::Applied);
            let mut guard = RUNTIME
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(current) = guard.as_mut() {
                current.assert_patch_applied = owned;
            }
        } else {
            log_line(
                "patch",
                &format!(
                    "plugin={PLUGIN_NAME} event=patch target=portal_loading_assert result=skipped reason=MainModuleUnknown"
                ),
            );
        }
    }

    SCS_RESULT_OK
}

fn shutdown_impl() {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);

    // 反序卸载运行期装配：先卸挂钩、清调度器队列，再注销 frame 回调并写 shutdown 行。
    let runtime = {
        let mut guard = RUNTIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.take()
    };
    if let Some(mut runtime) = runtime {
        teardown_runtime_impl(&mut runtime);
        log_line(
            "shutdown",
            &format!(
                "plugin={PLUGIN_NAME} plugin_version={PLUGIN_VERSION} hooks_uninstalled={} \
                 state=stopped result=ok",
                runtime.hooks.len()
            ),
        );
    }

    let state = {
        let mut guard = STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.take()
    };

    match state {
        Some(state) => {
            unregister_frame_start(&state);
            let frames = FRAME_COUNT.swap(0, Ordering::SeqCst);
            log_line(
                "shutdown",
                &format!(
                    "plugin={PLUGIN_NAME} plugin_version={PLUGIN_VERSION} telemetry_api={} \
                     frames_observed={frames} state=stopped result=ok",
                    format_scs_version(state.telemetry_version)
                ),
            );
            if let Some(log_fn) = state.engine_log {
                engine_log(
                    log_fn,
                    &format!(
                        "shutdown ok plugin_version={PLUGIN_VERSION} frames_observed={frames}"
                    ),
                );
            }
        }
        None => {
            log_line(
                "shutdown",
                &format!(
                    "plugin={PLUGIN_NAME} plugin_version={PLUGIN_VERSION} \
                     init=never_succeeded state=stopped result=ok"
                ),
            );
        }
    }
}

/// 反序卸载一个运行期装配，并清空调度器队列（通用存储，便于单测注入）。
fn teardown_impl<S: crate::portal::hook::SlotStore>(runtime: &mut RuntimeWiring, store: &S) {
    for hook in runtime.hooks.iter_mut().rev() {
        if let Err(error) = crate::portal::hook::uninstall(store, hook) {
            log_line(
                "anchor",
                &format!(
                    "plugin={PLUGIN_NAME} event=anchor anchor={} action=hook_uninstall result=failed reason={error}",
                    hook.name
                ),
            );
        }
    }
    // 清空待执行命令：泵一个空执行器把它们都弹出（不实际执行命令）。
    while runtime.scheduler.pending() > 0 {
        runtime.scheduler.pump(|_| (false, "dropped_on_shutdown".to_string()));
    }
}

/// 生产卸载：用进程内数据槽反序卸挂钩，并清空队列。
fn teardown_runtime_impl(runtime: &mut RuntimeWiring) {
    teardown_impl(runtime, &InProcessSlot);
    runtime.hooks.clear();
    // 还原「跳过越界断言」补丁（仅在本次确实打上过时）。
    if runtime.assert_patch_applied {
        if let Some(main_base) = main_module_base() {
            let mut patcher = InProcessCode;
            let outcome = remove_skip_assert(main_base, &mut patcher);
            log_line("patch", &patch_log_detail(outcome, main_base));
        }
        runtime.assert_patch_applied = false;
    }
}

/// 丢弃一个不再使用的运行期装配（重复初始化时调用）。
fn teardown_runtime(mut runtime: RuntimeWiring) {
    teardown_runtime_impl(&mut runtime);
}

/// 每帧驱动调度器 pump 一次；有结果时写 `event=teleport` / `event=cargo`。
fn pump_runtime() {
    let mut guard = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(runtime) = guard.as_mut() else {
        return;
    };
    let before = runtime.scheduler.results().len();
    runtime.scheduler.pump(execute_command);
    let results = runtime.scheduler.results();
    for result in &results[before..] {
        match &result.command {
            crate::sched::Command::Teleport(uid) => log_line(
                "teleport",
                &format!(
                    "plugin={PLUGIN_NAME} uid={uid} ok={} detail={} result={}",
                    result.ok,
                    result.detail,
                    if result.ok { "ok" } else { "failed" }
                ),
            ),
        }
    }
}

/// 执行单条命令。真实引擎内存写入（传送）不在本次范围，命令仅记录结果。
fn execute_command(command: &crate::sched::Command) -> (bool, String) {
    match command {
        crate::sched::Command::Teleport(uid) => {
            (false, format!("teleport uid={uid} not_implemented_in_wiring_scope"))
        }
    }
}

/// 按设计文档的装配顺序接上能力。任何一步失败都记日志、不 panic，继续后续步骤。
/// 解析主模块镜像并经闸门收敛锚点；无法取镜像时返回空锚点集合（全部不可信）。
///
/// 生产扫描的是**内存镜像**，`find_string` 命中的偏移即 RVA，所以用
/// [`AnchorOffsetBasis::Rva`]：`va = base + offset`，再问 PE 节区是否可写。
#[cfg(windows)]
fn resolve_anchors_gated() -> AnchorSet {
    use crate::probe::anchor::AnchorOffsetBasis;

    let base = match crate::probe::image::main_module_base() {
        Ok(base) => base,
        Err(_) => return AnchorSet::default(),
    };
    // PE 头在映射里保持文件布局，0x1000 字节足够解析节表。
    let headers = match crate::probe::image::read_checked(base, 0x1000) {
        Ok(bytes) => bytes,
        Err(_) => return AnchorSet::default(),
    };
    let info = match crate::probe::image::parse_pe(&headers) {
        Ok(info) => info,
        Err(_) => return AnchorSet::default(),
    };
    let size = info.size_of_image as usize;
    let image = match crate::probe::image::read_checked(base, size) {
        Ok(bytes) => bytes,
        Err(_) => return AnchorSet::default(),
    };
    let module = ModuleImage::from_pe(base, &info);
    let trusted = TrustedAddresses::new(base, info.sections.clone());
    crate::probe::anchor::resolve_anchors_checked(
        &image,
        &module,
        crate::probe::anchor::DEFAULT_SPECS,
        40,
        &trusted,
        AnchorOffsetBasis::Rva,
    )
}

#[cfg(not(windows))]
fn resolve_anchors_gated() -> AnchorSet {
    AnchorSet::default()
}

/// 传送接线判定（纯函数，供 `init_impl` 与保持性测试共用）。
///
/// 返回应安装的挂钩清单：`Some` 表示两个锚点都可信且档位允许；`None` 表示
/// fail-closed（不写任何内存）。
pub fn portal_wiring_decision(
    boot_plan: &boot::BootPlan,
    anchors: &AnchorSet,
) -> PortalWiringDecision {
    if !boot_plan.portal_enabled() {
        return PortalWiringDecision::DisabledByTier;
    }
    match (anchors.portal_ui_lookup, anchors.portal_activate) {
        (Some(ui), Some(activate)) if anchors.ability_for_portal() => {
            PortalWiringDecision::Install(vec![("portal_ui_lookup", ui), ("portal_activate", activate)])
        }
        _ => PortalWiringDecision::AnchorUntrusted,
    }
}

/// 传送接线判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalWiringDecision {
    /// 两个锚点可信，按清单安装。
    Install(Vec<(&'static str, crate::probe::anchor::Address)>),
    /// 档位不允许（非 Tier1）。
    DisabledByTier,
    /// 锚点不可信 / 缺失，fail-closed。
    AnchorUntrusted,
}

impl PortalWiringDecision {
    /// 最终状态：只有 Install 才是 enabled。
    pub fn status(&self) -> PortalStatus {
        match self {
            PortalWiringDecision::Install(_) => PortalStatus::Degraded, // 实际装成功才升 Enabled
            _ => PortalStatus::Degraded,
        }
    }

    /// 应安装的挂钩清单；`None` 表示什么都不装（绝不写内存）。
    pub fn install_slots(&self) -> Option<Vec<(&'static str, crate::probe::anchor::Address)>> {
        match self {
            PortalWiringDecision::Install(slots) => Some(slots.clone()),
            _ => None,
        }
    }
}

/// 按传送接线判定，用调用方给的安装函数装挂钩，返回实际安装成功的个数。
///
/// `install` 返回 `Option<Hook>`：`None` 表示该次安装被拒绝/失败。`init_impl`
/// 把 `install` 绑定到真实的 [`InProcessSlot`]，测试用计数桩验证「不可信锚点
/// 一次 install 都不调」。
pub fn install_portal_hooks<F>(
    decision: &PortalWiringDecision,
    mut install: F,
) -> Vec<Hook>
where
    F: FnMut(&'static str, crate::probe::anchor::Address) -> Option<Hook>,
{
    let Some(slots) = decision.install_slots() else {
        return Vec::new();
    };
    let mut hooks = Vec::new();
    for (name, slot) in slots {
        if let Some(hook) = install(name, slot) {
            hooks.push(hook);
        }
    }
    hooks
}

fn unregister_frame_start(state: &TelemetryState) {
    if let Some(unregister_from_event) = state.unregister_from_event {
        // SAFETY: 签名与 scs_telemetry_unregister_from_event_t 一致；引擎允许在
        // scs_telemetry_shutdown 中注销事件回调。
        let code = unsafe { unregister_from_event(SCS_TELEMETRY_EVENT_FRAME_START) };
        if code != SCS_RESULT_OK {
            log_line(
                "shutdown",
                &format!("plugin={PLUGIN_NAME} event=frame_start unregister=warning code={code}"),
            );
        }
    }
}

/// `frame_start` 回调。本任务记录第一次触发；后续单写者调度会在游戏线程里 pump。
unsafe extern "system" fn frame_start_callback(
    event: u32,
    event_info: *const c_void,
    _context: *mut c_void,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if SHUTDOWN_REQUESTED.load(Ordering::Relaxed) || event != SCS_TELEMETRY_EVENT_FRAME_START {
            return;
        }
        let frame = FRAME_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
        if frame == 1 {
            let info = if event_info.is_null() { "null" } else { "present" };
            log_line(
                "frame_start",
                &format!("plugin={PLUGIN_NAME} seq={frame} event_info={info} result=ok"),
            );
        }
        // 每帧驱动一次调度器 pump（同一时刻最多一个活跃执行者，见 sched::Scheduler）。
        pump_runtime();
    }));
}

/// 读取 SDK 提供的 NUL 结尾 UTF-8 字符串；空指针返回空串。
///
/// # Safety
///
/// `pointer` 必须是有效的 NUL 结尾字符串或空指针。
unsafe fn read_scs_string(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    // SAFETY: SDK 保证该指针在初始化调用期间有效且以 NUL 结尾。
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned()
}

// ---------------------------------------------------------------------------
// 日志（委托给 journal 模块）。
// ---------------------------------------------------------------------------

fn log_line(event: &str, detail: &str) {
    if let Some(path) = plugin_log_path() {
        Journal::new(path, journal::LOG_MAX_BYTES).log_line(event, detail);
    }
}

fn plugin_log_path() -> Option<PathBuf> {
    current_module_dir().map(|dir| dir.join(PLUGIN_NAME).join(format!("{PLUGIN_NAME}.log")))
}

fn engine_log(log_fn: ScsLogFn, message: &str) {
    let Ok(message) = CString::new(message) else {
        return;
    };
    // SAFETY: 引擎日志函数在插件生命周期内有效，message 是有效的 NUL 结尾字符串。
    unsafe {
        log_fn(SCS_LOG_TYPE_MESSAGE, message.as_ptr());
    }
}

/// 取 `eurotrucks2.exe`（宿主进程主模块）的内存基址；取不到返回 `None`。
///
/// 用 `GetModuleHandleW(NULL)` 拿主模块句柄——本函数在宿主进程内运行，
/// 主模块即游戏本体。
fn main_module_base() -> Option<u64> {
    // SAFETY: 传 NULL 取主模块句柄；失败返回 0。
    let module = unsafe { GetModuleHandleW(None) }.ok()?;
    if module.is_invalid() {
        return None;
    }
    Some(module.0 as u64)
}

/// 取本 DLL 所在目录（`...\bin\win_x64\plugins`）。
fn current_module_dir() -> Option<PathBuf> {
    let mut module = HMODULE::default();
    // 用本函数自身的地址定位模块，避免 GetModuleHandleW(NULL) 拿到 exe 句柄。
    let address = current_module_dir as *const () as *const u16;
    // SAFETY: address 指向本模块代码；UNCHANGED_REFCOUNT 不增加引用计数。
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(address),
            &mut module,
        )
    };
    if !ok.as_bool() {
        return None;
    }
    let mut buffer = [0u16; 1024];
    // SAFETY: buffer 可写且长度与传入的切片一致。
    let length = unsafe { GetModuleFileNameW(module, &mut buffer) } as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    let full_path = PathBuf::from(String::from_utf16_lossy(&buffer[..length]));
    full_path.parent().map(Path::to_path_buf)
}

// ---------------------------------------------------------------------------
// 游戏版本探测。
//
// SCS 初始化参数里只有 `game_name`/`game_id`/`game_version`（遥测 API 版本，
// 如 1.18），没有补丁号；补丁号由游戏自己写在 `<homedir>\Euro Truck Simulator
// 2\game.log.txt` 的 `init ver.` 行。插件 init 被调用时该行已写好，这里只读解析，
// 不修改任何文件。
// ---------------------------------------------------------------------------

fn detect_game_patch() -> Option<String> {
    let path = game_log_path()?;
    let text = read_text_prefix(&path, 1024 * 1024)?;
    let raw = extract_game_patch(&text)?;
    let normalized = normalize_game_patch(&raw);
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

fn game_log_path() -> Option<PathBuf> {
    let base_home = homedir_from_command_line().or_else(default_base_home)?;
    Some(base_home.join("Euro Truck Simulator 2").join("game.log.txt"))
}

fn homedir_from_command_line() -> Option<PathBuf> {
    parse_homedir(std::env::args_os().skip(1))
}

fn parse_homedir<I>(mut arguments: I) -> Option<PathBuf>
where
    I: Iterator<Item = std::ffi::OsString>,
{
    while let Some(argument) = arguments.next() {
        let text = argument.to_string_lossy();
        if text.eq_ignore_ascii_case("-homedir") || text.eq_ignore_ascii_case("--homedir") {
            return arguments.next().map(PathBuf::from);
        }
        if let Some(value) = text
            .strip_prefix("-homedir=")
            .or_else(|| text.strip_prefix("--homedir="))
        {
            if !value.is_empty() {
                return Some(PathBuf::from(value));
            }
        }
    }
    None
}

fn default_base_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|profile| PathBuf::from(profile).join("Documents"))
}

fn read_text_prefix(path: &Path, max_bytes: u64) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut buffer = Vec::new();
    file.take(max_bytes).read_to_end(&mut buffer).ok()?;
    Some(String::from_utf8_lossy(&buffer).into_owned())
}

/// 从 `game.log.txt` 取 `init ver.` 后面的版本 token，例如 `1.62.3.3s`。
fn extract_game_patch(log_text: &str) -> Option<String> {
    const MARKER: &str = "init ver.";
    let start = log_text.find(MARKER)? + MARKER.len();
    let raw: String = log_text[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '(' && *c != ')')
        .collect();
    if raw.is_empty() {
        None
    } else {
        Some(raw)
    }
}

/// 去掉尾部构建后缀（Steam 版是 `s`：`1.62.3.3s` → `1.62.3.3`）。
fn normalize_game_patch(raw: &str) -> String {
    let mut value = raw;
    while let Some(last) = value.chars().next_back() {
        if last.is_ascii_digit() || last == '.' {
            break;
        }
        value = &value[..value.len() - last.len_utf8()];
    }
    value.trim_end_matches('.').to_string()
}

// ---------------------------------------------------------------------------
// 链接自检（任务 1.1 建立；确认后续模块要用的依赖链路可用）。
// ---------------------------------------------------------------------------

#[derive(serde::Serialize)]
struct SelfCheckReport {
    plugin: &'static str,
    version: &'static str,
    expected_game_version: &'static str,
}

/// 确认 `serde`/`serde_json`/`flate2`/`windows` 四条依赖链路可用，返回一行摘要。
pub fn linkage_self_check() -> String {
    let report = SelfCheckReport {
        plugin: PLUGIN_NAME,
        version: PLUGIN_VERSION,
        expected_game_version: EXPECTED_GAME_VERSION,
    };
    let json = serde_json::to_string(&report).unwrap_or_default();

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    {
        let _ = encoder.write_all(json.as_bytes());
    }
    let compressed_len = encoder.finish().map(|b| b.len()).unwrap_or(0);

    #[cfg(windows)]
    let module_ok = unsafe {
        windows::Win32::System::LibraryLoader::GetModuleHandleW(windows::core::PCWSTR::null()).is_ok()
    };
    #[cfg(not(windows))]
    let module_ok = true;

    format!(
        "{}|zlib={}B|module_handle_ok={}",
        json, compressed_len, module_ok
    )
}

// ---------------------------------------------------------------------------
// 测试：只覆盖纯函数，不触碰 Win32。
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_constants_are_stable() {
        assert_eq!(PLUGIN_NAME, "ets2_xmas_portal");
        assert_eq!(PLUGIN_VERSION, env!("CARGO_PKG_VERSION"));
        assert_eq!(EXPECTED_GAME_VERSION, "1.62.3.3");
    }

    #[test]
    fn linkage_self_check_runs_all_dependency_chains() {
        let line = linkage_self_check();
        assert!(line.contains("\"plugin\":\"ets2_xmas_portal\""), "{line}");
        assert!(line.contains("zlib="), "{line}");
        #[cfg(windows)]
        assert!(line.contains("module_handle_ok=true"), "{line}");
    }

    #[test]
    fn abi_struct_layout_matches_sdk_header() {
        assert_eq!(std::mem::size_of::<ScsSdkInitParamsV100>(), 32);
        assert_eq!(std::mem::size_of::<ScsTelemetryInitParamsV100>(), 64);
    }

    #[test]
    fn telemetry_version_predicate_and_format() {
        assert!(is_supported_telemetry_version(SCS_TELEMETRY_VERSION_1_00));
        assert!(is_supported_telemetry_version(SCS_TELEMETRY_VERSION_1_01));
        assert!(!is_supported_telemetry_version(2 << 16));
        assert_eq!(format_scs_version((1 << 16) | 1), "1.1");
        assert_eq!(format_scs_version(1 << 16), "1.0");
    }

    #[test]
    fn extracts_and_normalizes_game_patch() {
        let text = "00:00:08.601 : Euro Truck Simulator 2 init ver.1.62.3.3s (rev. 7173c707daa0)";
        let raw = extract_game_patch(text).expect("patch token");
        assert_eq!(raw, "1.62.3.3s");
        assert_eq!(normalize_game_patch(&raw), EXPECTED_GAME_VERSION);
    }

    #[test]
    fn parses_homedir_forms() {
        let args = vec![
            std::ffi::OsString::from("-homedir"),
            std::ffi::OsString::from(r"X:\save dir"),
            std::ffi::OsString::from("-other"),
        ];
        assert_eq!(
            parse_homedir(args.into_iter()),
            Some(PathBuf::from(r"X:\save dir"))
        );
        let args = vec![std::ffi::OsString::from(r"-homedir=X:\save dir")];
        assert_eq!(
            parse_homedir(args.into_iter()),
            Some(PathBuf::from(r"X:\save dir"))
        );
        assert_eq!(
            parse_homedir(vec![std::ffi::OsString::from("-foo")].into_iter()),
            None
        );
    }

    use crate::probe::anchor::Address;
    use crate::portal::hook::SlotStore;
    use crate::sched::{Command, Scheduler};
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// 内存数据槽（与平台无关），用于验证安装/卸载语义。
    struct CellSlot(RefCell<HashMap<u64, u64>>);
    impl crate::portal::hook::SlotStore for CellSlot {
        fn read(&self, address: u64) -> Option<u64> {
            self.0.borrow().get(&address).copied()
        }
        fn write(&self, address: u64, value: u64) -> bool {
            match self.0.borrow_mut().get_mut(&address) {
                Some(slot) => {
                    *slot = value;
                    true
                }
                None => false,
            }
        }
    }

    #[test]
    fn teardown_uninstalls_all_hooks_in_reverse_and_restores_originals() {
        let mut map = HashMap::new();
        map.insert(0x1000u64, 0xAAAAu64);
        map.insert(0x2000u64, 0xBBBBu64);
        let store = CellSlot(RefCell::new(map));
        let mut runtime = RuntimeWiring {
            scheduler: Scheduler::new(),
            hooks: Vec::new(),
            assert_patch_applied: false,
        };
        runtime.hooks.push(
            crate::portal::hook::install(&store, "portal_ui_lookup", Address(0x1000), 0x1111)
                .expect("install ui"),
        );
        runtime.hooks.push(
            crate::portal::hook::install(&store, "portal_activate", Address(0x2000), 0x2222)
                .expect("install activate"),
        );
        assert_eq!(runtime.hooks.len(), 2);
        assert!(runtime.hooks.iter().all(|h| h.installed));

        teardown_impl(&mut runtime, &store);

        assert!(
            runtime.hooks.iter().all(|h| !h.installed),
            "every hook must be installed=false after shutdown teardown"
        );
        assert_eq!(store.read(0x1000), Some(0xAAAA), "original restored");
        assert_eq!(store.read(0x2000), Some(0xBBBB), "original restored");
    }

    #[test]
    fn frame_pump_keeps_max_active_at_most_one_and_drains_queue() {
        let mut runtime = RuntimeWiring {
            scheduler: Scheduler::new(),
            hooks: Vec::new(),
            assert_patch_applied: false,
        };
        for uid in 0..5u64 {
            runtime.scheduler.submit(Command::Teleport(uid));
        }
        // 连续多帧各泵一次。
        for _ in 0..3 {
            runtime.scheduler.pump(|_| (true, "ok".to_string()));
        }
        assert!(runtime.scheduler.max_active() <= 1, "max_active must stay <= 1");
        assert_eq!(runtime.scheduler.active(), 0);
        assert_eq!(runtime.scheduler.pending(), 0);
        assert_eq!(runtime.scheduler.results().len(), 5);
    }

    #[test]
    fn pump_runtime_drives_the_shared_scheduler() {
        // 独占全局 RUNTIME（仅本测试触碰），验证每帧 pump 会清空队列。
        let mut sched = Scheduler::new();
        for uid in 0..4u64 {
            sched.submit(Command::Teleport(uid));
        }
        {
            let mut guard = RUNTIME
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = Some(RuntimeWiring {
                scheduler: sched,
                hooks: Vec::new(),
                assert_patch_applied: false,
            });
        }
        pump_runtime();
        {
            let guard = RUNTIME
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let runtime = guard.as_ref().expect("runtime installed");
            assert!(runtime.scheduler.max_active() <= 1);
            assert_eq!(runtime.scheduler.pending(), 0);
            assert_eq!(runtime.scheduler.results().len(), 4);
        }
        *RUNTIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

}

// 测试专用数据供给（编译期嵌入 data/ 字节）。放在文件末尾，避免 `#[cfg(test)]`
// 出现在 `init_impl` 之前——扫描类用例按 `#[cfg(test)]` 截断文件取生产代码。
#[cfg(test)]
pub mod testdata;
