//! 插件自带数据层（传送相关）。

pub mod contract;
pub mod gen;
pub mod gen_companion;

pub use contract::{
    load_and_validate, load_from_dir, status_for_schema, validate_portal_map, validate_ui_patch,
    ContractError,
};
pub use gen::{generate, DataBundle};
pub use crate::data_model::{DataStatus, PortalMap, PortalMapPair, UiPatch, UiPatchFile, SCHEMA_VERSION};
