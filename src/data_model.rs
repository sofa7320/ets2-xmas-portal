//! 插件自带数据（传送相关）：`portal-map.json`、`ui-patch.json`。
//!
//! 这两份数据由离线生成器 `bin/gen_data` 产出，release 版编进单 DLL，debug 版外置
//! 同名文件。加载时只读一次；版本不受支持即降级到 `Unsupported`。
//!
//! **货物数据（`cargo-index.json`）已随能力分离到独立 crate `ets2_xmas_cargo`**，
//! 本插件不再定义其类型、不再生成、不再加载。

use serde::{Deserialize, Serialize};

/// `portal-map.json` / `ui-patch.json` 的当前 schema 版本。
pub const SCHEMA_VERSION: u32 = 1;

/// `portal-map.json` 的一条配对。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalMapPair {
    pub source_uid: String,
    pub destination_uid: String,
    #[serde(default)]
    pub destination_path_first_node_uid: Option<String>,
    pub forward: bool,
    pub city: String,
    pub company: String,
}

/// `portal-map.json`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalMap {
    pub schema: u32,
    pub source: String,
    pub generated_from: Vec<String>,
    pub pairs: Vec<PortalMapPair>,
}

/// `ui-patch.json` 的一个内置文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiPatchFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// `ui-patch.json`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiPatch {
    pub schema: u32,
    pub files: Vec<UiPatchFile>,
    pub texts: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
}

/// 数据降级判定：只有当前版本才认，其余（含缺失）都当不支持。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataStatus {
    Supported,
    Unsupported,
}

impl DataStatus {
    /// 界面/传送数据（`portal-map.json`、`ui-patch.json`）的版本判定。
    pub fn from_schema(schema: u32) -> Self {
        if schema == SCHEMA_VERSION {
            DataStatus::Supported
        } else {
            DataStatus::Unsupported
        }
    }
}

impl PortalMap {
    /// 以确定性字节序列化（用于「连跑两次哈希相同」）。
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("serialize portal-map");
        bytes.push(b'\n');
        bytes
    }
}

impl UiPatch {
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("serialize ui-patch");
        bytes.push(b'\n');
        bytes
    }
}
