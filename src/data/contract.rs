//! 自带数据契约校验（传送相关）。
//!
//! 加载 `portal-map.json` 与 `ui-patch.json` 时按 schema 与内部不变量校验：
//!
//! * `portal-map.json` / `ui-patch.json` 要求 `schema == 1`，否则整份数据判为不支持；
//! * `portal-map.json` 的配对按 `(source_uid, destination_uid)` 唯一；
//!   （真实数据是多对多：同一 source 可对多个 destination，因此「唯一」指的是
//!   配对本身唯一，而不是 source/destination 各自唯一。）
//! * `ui-patch.json` 每个文件的 `sha256` 与实际字节相符、`bytes` 与字节长度相符。
//!
//! **货物数据（`cargo-index.json`）的校验已随能力分离到独立 crate `ets2_xmas_cargo`。**

use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use crate::data_model::{DataStatus, PortalMap, UiPatch, SCHEMA_VERSION};

/// 契约错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractError {
    SchemaMismatch(u32),
    DuplicatePair(String),
    HashMismatch(String),
    SizeMismatch(String),
    Io(String),
    Json(String),
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContractError::SchemaMismatch(schema) => {
                write!(f, "数据 schema={schema} 不受支持（需 {SCHEMA_VERSION}）")
            }
            ContractError::DuplicatePair(key) => write!(f, "重复的配对：{key}"),
            ContractError::HashMismatch(path) => write!(f, "sha256 与字节不符：{path}"),
            ContractError::SizeMismatch(path) => write!(f, "声明字节数与实际不符：{path}"),
            ContractError::Io(message) => write!(f, "读取失败：{message}"),
            ContractError::Json(message) => write!(f, "JSON 解析失败：{message}"),
        }
    }
}

impl std::error::Error for ContractError {}

/// schema 是否被支持（portal-map / ui-patch）；非 1 即降级 `Unsupported`。
pub fn status_for_schema(schema: u32) -> DataStatus {
    DataStatus::from_schema(schema)
}

/// 校验 `portal-map.json`。
pub fn validate_portal_map(map: &PortalMap) -> Result<(), ContractError> {
    if status_for_schema(map.schema) == DataStatus::Unsupported {
        return Err(ContractError::SchemaMismatch(map.schema));
    }
    let mut seen = HashSet::new();
    for pair in &map.pairs {
        let key = format!("{}->{}", pair.source_uid, pair.destination_uid);
        if !seen.insert(key.clone()) {
            return Err(ContractError::DuplicatePair(key));
        }
    }
    Ok(())
}

/// 校验 `ui-patch.json`：每个文件声明的 `sha256`/`bytes` 与 `bytes_of(path)` 提供的
/// 实际字节相符。
pub fn validate_ui_patch(
    patch: &UiPatch,
    bytes_of: impl Fn(&str) -> Option<Vec<u8>>,
) -> Result<(), ContractError> {
    if status_for_schema(patch.schema) == DataStatus::Unsupported {
        return Err(ContractError::SchemaMismatch(patch.schema));
    }
    for file in &patch.files {
        let Some(bytes) = bytes_of(&file.path) else {
            return Err(ContractError::Io(format!("缺内置文件 {}", file.path)));
        };
        if bytes.len() as u64 != file.bytes {
            return Err(ContractError::SizeMismatch(file.path.clone()));
        }
        let actual = crate::hash_sha256::sha256_hex(&bytes);
        if actual != file.sha256 {
            return Err(ContractError::HashMismatch(file.path.clone()));
        }
    }
    Ok(())
}

/// 从目录加载两份 JSON（`portal-map.json`、`ui-patch.json`）。
pub fn load_from_dir(dir: &Path) -> Result<(PortalMap, UiPatch), ContractError> {
    let read = |name: &str| -> Result<Vec<u8>, ContractError> {
        std::fs::read(dir.join(name)).map_err(|e| ContractError::Io(format!("{name}: {e}")))
    };
    let portal: PortalMap = serde_json::from_slice(&read("portal-map.json")?)
        .map_err(|e| ContractError::Json(format!("portal-map.json: {e}")))?;
    let ui: UiPatch = serde_json::from_slice(&read("ui-patch.json")?)
        .map_err(|e| ContractError::Json(format!("ui-patch.json: {e}")))?;
    Ok((portal, ui))
}

/// 加载并校验两份数据；失败即整体降级 `Unsupported`。
pub fn load_and_validate(
    dir: &Path,
    bytes_of: impl Fn(&str) -> Option<Vec<u8>>,
) -> Result<(PortalMap, UiPatch), ContractError> {
    let (portal, ui) = load_from_dir(dir)?;
    validate_portal_map(&portal)?;
    validate_ui_patch(&ui, bytes_of)?;
    Ok((portal, ui))
}

/// 生产路径：从插件**运行时**数据目录（[`crate::paths::plugin_data_dir`]）加载并校验。
///
/// 数据目录不存在时返回 `ContractError::Io`，由调用方降级为 `DataDirMissing`，不 panic。
pub fn load_from_plugin_data_dir(
    bytes_of: impl Fn(&str) -> Option<Vec<u8>>,
) -> Result<(PortalMap, UiPatch), ContractError> {
    let dir = crate::paths::plugin_data_dir().ok_or_else(|| {
        ContractError::Io("plugin data dir missing (ets2_xmas_portal\\data)".to_string())
    })?;
    load_and_validate(&dir, bytes_of)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_model::{PortalMapPair, UiPatchFile};
    use std::collections::BTreeMap;

    fn ui_bytes_of(path: &str) -> Option<Vec<u8>> {
        if path == "ui/online/portal_teleport.sii" {
            crate::portal::ui::embedded_portal_teleport().map(<[u8]>::to_vec)
        } else {
            None
        }
    }

    #[test]
    fn generated_portal_data_satisfies_contract() {
        // 数据以本机自备资产写进临时目录（不依赖 CARGO_MANIFEST_DIR 拼目录）。
        // 仓库不携带这两份 JSON；未准备时明确跳过。
        let Some(dir) = crate::testdata::write_portal_bundle_to_temp("contract") else {
            eprintln!(
                "skip: local assets not prepared ({} missing); see docs/ASSETS.md",
                crate::assets::missing().join(", ")
            );
            return;
        };
        let result = load_and_validate(&dir, ui_bytes_of);
        let (portal, patch) = result.expect("generated portal data should pass contract");
        assert_eq!(portal.schema, 1);
        assert_eq!(patch.schema, 1);
        // pairs 的 (source,dest) 唯一。
        let mut seen = HashSet::new();
        for pair in &portal.pairs {
            assert!(seen.insert((pair.source_uid.clone(), pair.destination_uid.clone())));
        }
        assert_eq!(patch.files.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn schema_not_1_is_unsupported() {
        assert_eq!(status_for_schema(1), DataStatus::Supported);
        assert_eq!(status_for_schema(2), DataStatus::Unsupported);
        assert_eq!(status_for_schema(0), DataStatus::Unsupported);

        let bad_map = PortalMap {
            schema: 2,
            source: "x".into(),
            generated_from: vec![],
            pairs: vec![],
        };
        assert_eq!(
            validate_portal_map(&bad_map),
            Err(ContractError::SchemaMismatch(2))
        );
    }

    #[test]
    fn duplicate_pair_detected() {
        let pair = PortalMapPair {
            source_uid: "1".into(),
            destination_uid: "2".into(),
            destination_path_first_node_uid: None,
            forward: true,
            city: "a".into(),
            company: "c".into(),
        };
        let dup_pair = PortalMap {
            schema: 1,
            source: "x".into(),
            generated_from: vec![],
            pairs: vec![pair.clone(), pair],
        };
        assert!(matches!(
            validate_portal_map(&dup_pair),
            Err(ContractError::DuplicatePair(_))
        ));
    }

    #[test]
    fn ui_patch_hash_and_size_mismatch_detected() {
        let bytes = b"hello ui".to_vec();
        let good = crate::hash_sha256::sha256_hex(&bytes);
        let mut texts = BTreeMap::new();
        texts.insert("zh_cn".to_string(), BTreeMap::new());

        let ok_patch = UiPatch {
            schema: 1,
            files: vec![UiPatchFile {
                path: "ui/online/portal_teleport.sii".into(),
                bytes: bytes.len() as u64,
                sha256: good.clone(),
            }],
            texts: texts.clone(),
        };
        assert_eq!(
            validate_ui_patch(&ok_patch, |_| Some(bytes.clone())),
            Ok(())
        );

        let bad_hash = UiPatch {
            files: vec![UiPatchFile {
                path: "ui/online/portal_teleport.sii".into(),
                bytes: bytes.len() as u64,
                sha256: "00".repeat(32),
            }],
            ..ok_patch.clone()
        };
        assert!(matches!(
            validate_ui_patch(&bad_hash, |_| Some(bytes.clone())),
            Err(ContractError::HashMismatch(_))
        ));

        let bad_size = UiPatch {
            files: vec![UiPatchFile {
                path: "ui/online/portal_teleport.sii".into(),
                bytes: 999,
                sha256: good,
            }],
            ..ok_patch
        };
        assert!(matches!(
            validate_ui_patch(&bad_size, |_| Some(bytes.clone())),
            Err(ContractError::SizeMismatch(_))
        ));
    }
}
