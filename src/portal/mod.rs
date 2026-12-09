//! 传送门能力：数据解析、界面检查与运行时（逐步加入）。

pub mod activate;
pub mod code_patch;
pub mod hook;
pub mod parse;
pub mod resource_check;
pub mod roundtrip;
pub mod teleport_writer;
pub mod ui;
pub mod ui_check;

pub use activate::{
    ActivateState, PortalError, RejectCode, RequestOutcome, TeleportStateMachine,
    TELEPORT_TIMEOUT_MS,
};
pub use hook::{install, uninstall, Hook, HookError, PortalHookPlan, SlotStore};
pub use code_patch::{
    apply_skip_assert, patch_log_detail, patch_site, remove_skip_assert, PatchOutcome,
    ASSERT_SITE_RVA, EARLY_RET_RVA,
};
pub use resource_check::{check_companion_resource, ResourceCheck, COMPANION_TOBJ_PATH};
pub use roundtrip::{apply_trip, resolve_entry, RoundTrip, TripResult};
pub use parse::{PortalDef, PortalDefRegistry, PortalPair, PortalRegistry};
pub use teleport_writer::{
    is_position_sane, CoordWriter, TeleportWriter, WriteOutcome, WriteReject,
};
pub use ui::{embedded_portal_teleport, PatchSource, UiProvider, TEXT_KEY, UI_PATH};
pub use ui_check::{check_portal_ui, UiPatchCheck, LOCALES};
