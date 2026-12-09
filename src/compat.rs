//! 兼容读取与降级（迁移任务）。
//!
//! 读取方逐项兼容，且**不改写、不迁移**旧格式数据：
//!
//! * 自带 JSON 的 `schema`：`schema != 1` 降级为 `Unsupported`（见 `data::contract`）；
//! * 1.57 归档：只读对照，用同一 HashFS 读取器解析，字段同源；
//! * 1.60 / 1.61 归档：分级为 `Tier2`，货物只探测；
//! * mod 的 `package_version "1.57"`：读取并接受，不因声明版本较旧而拒绝；
//! * 任一读取失败（归档打不开）走 `ModNotMounted`，不崩溃。
//!
//! 只读：所有函数都不写归档/存档，也不迁移旧数据。

use crate::archive::hashfs::Archive;
use crate::archive::zipfs::ZipArchive;
use crate::archive::HashfsError;
use crate::boot::{classify, CompatTier};
use std::fmt;
use std::path::Path;

/// 兼容读取错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompatError {
    /// mod 归档未挂载/读不到。
    ModNotMounted(String),
    /// 自带数据 schema 不受支持。
    UnsupportedSchema(u32),
    /// 归档结构损坏。
    Corrupt(String),
}

impl fmt::Display for CompatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompatError::ModNotMounted(why) => write!(f, "mod 未挂载：{why}"),
            CompatError::UnsupportedSchema(s) => write!(f, "自带数据 schema={s} 不受支持"),
            CompatError::Corrupt(why) => write!(f, "归档损坏：{why}"),
        }
    }
}

impl std::error::Error for CompatError {}

impl From<HashfsError> for CompatError {
    fn from(error: HashfsError) -> Self {
        match error {
            HashfsError::Io(message) => CompatError::ModNotMounted(message),
            HashfsError::NotHashfs => CompatError::Corrupt("not HashFS".to_string()),
            HashfsError::UnsupportedVersion(v) => CompatError::Corrupt(format!("HashFS v{v}")),
            HashfsError::Corrupt(reason) => CompatError::Corrupt(reason.to_string()),
            HashfsError::Empty => CompatError::Corrupt("empty tables".to_string()),
        }
    }
}

/// 打开一个 SCS 归档（`.scs`）用于只读访问；失败映射到 `ModNotMounted`/`Corrupt`，不 panic。
pub fn open_scs(path: &Path) -> Result<Archive, CompatError> {
    Archive::open(path).map_err(CompatError::from)
}

/// 打开一个 mod zip 用于只读访问；失败映射到 `ModNotMounted`。
pub fn open_mod_zip(path: &Path) -> Result<ZipArchive, CompatError> {
    if !path.exists() {
        return Err(CompatError::ModNotMounted(format!(
            "路径不存在：{}",
            path.display()
        )));
    }
    ZipArchive::open(path).map_err(|e| CompatError::ModNotMounted(e.to_string()))
}

/// 从 mod `manifest.sii` 文本读取 `package_version`（例如 `"1.57"`）。
pub fn read_package_version(manifest_text: &str) -> Option<String> {
    for line in manifest_text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("package_version") {
            let rest = rest.trim_start_matches(|c: char| c == ':' || c.is_whitespace());
            let value = crate::sii::unquote(rest);
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

/// mod 装载判定：读取 `manifest.sii` 并接受它（不看它声明的版本是否较旧）。
///
/// 返回 `(package_version, accepted)`；读不到 manifest → `ModNotMounted`。
pub fn accept_mod(mod_zip: &Path) -> Result<(String, bool), CompatError> {
    let mut zip = open_mod_zip(mod_zip)?;
    let manifest = zip
        .read_text("manifest.sii")
        .ok_or_else(|| CompatError::ModNotMounted("缺 manifest.sii".to_string()))?;
    let version =
        read_package_version(&manifest).ok_or_else(|| CompatError::ModNotMounted("manifest 无 package_version".to_string()))?;
    // 旧版本号一律接受（需求「应继续」条款）。
    Ok((version, true))
}

/// 某版本是否走 Tier2（传送启用、货物只探测）。
pub fn is_tier2(version: &str) -> bool {
    classify(version) == CompatTier::Tier2
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 可选的圣诞地图 mod zip：由环境变量 `ETS2_TEST_MOD_ZIP` 指定。
    fn mod_zip() -> Option<PathBuf> {
        let path = PathBuf::from(std::env::var_os("ETS2_TEST_MOD_ZIP")?);
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    /// 可选的 1.57 `dlc_christmas.scs`：由环境变量 `ETS2_TEST_DLC_157` 指定。
    fn archive_157() -> Option<PathBuf> {
        let path = PathBuf::from(std::env::var_os("ETS2_TEST_DLC_157")?);
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    /// 用例 1：自带 JSON 的 schema 读取，!=1 降级 Unsupported。
    #[test]
    fn case1_schema_read_degrades_unsupported() {
        use crate::data::contract::status_for_schema;
        use crate::data_model::DataStatus;
        assert_eq!(status_for_schema(1), DataStatus::Supported);
        assert_eq!(status_for_schema(2), DataStatus::Unsupported);
    }

    /// 用例 2：1.57 归档只读解析，字段同源（用同一 HashFS 读取器）。
    #[test]
    fn case2_157_archive_read_only_parse() {
        let Some(path) = archive_157() else {
            eprintln!("skip: 1.57 dlc_christmas.scs not present");
            return;
        };
        let before = std::fs::metadata(&path).unwrap().len();
        let mut archive = open_scs(&path).expect("open 1.57 archive");
        assert!(!archive.is_empty());
        // 读取一个已知文件，字段同源（与 1.62 同结构）。
        let manifest = archive.read_text("dlc_christmas.manifest.sii").expect("manifest");
        assert!(manifest.contains("eut2_christmas"), "{manifest}");
        // 只读：文件大小未变。
        let after = std::fs::metadata(&path).unwrap().len();
        assert_eq!(before, after, "read must not modify the archive");
    }

    /// 用例 3：1.60/1.61 归档 → Tier2（货物只探测）。
    #[test]
    fn case3_160_161_are_tier2() {
        assert!(is_tier2("1.60.0.91"));
        assert!(is_tier2("1.61.1.9"));
        assert_eq!(classify("1.61.1.9"), CompatTier::Tier2);
        let features = classify("1.61.1.9").features();
        assert!(features.portal && !features.cargo, "Tier2: portal on, cargo probe-only");
        // 1.62.3.3 不是 Tier2。
        assert!(!is_tier2("1.62.3.3"));
    }

    /// 用例 4：mod package_version "1.57" 读取并接受。
    #[test]
    fn case4_mod_package_version_157_accepted() {
        let Some(path) = mod_zip() else {
            eprintln!("skip: mod zip not present");
            return;
        };
        let (version, accepted) = accept_mod(&path).expect("accept mod");
        assert_eq!(version, "1.57");
        assert!(accepted, "package_version 1.57 must be accepted, not rejected");
    }

    #[test]
    fn read_package_version_parses_quoted_value() {
        let text = "SiiNunit\n{\nmod_package : .latest\n{\n\tpackage_version: \"1.57\"\n\tauthor: \"x\"\n}\n}\n";
        assert_eq!(read_package_version(text).as_deref(), Some("1.57"));
        assert_eq!(read_package_version("no version here"), None);
    }

    /// 读取失败 → ModNotMounted（不崩溃）。
    #[test]
    fn missing_archive_reports_mod_not_mounted_not_panic() {
        let path = std::path::Path::new(r"Z:\definitely\not\here\mod.zip");
        assert!(
            matches!(open_mod_zip(path), Err(CompatError::ModNotMounted(_))),
            "missing mod zip must be ModNotMounted"
        );
        assert!(
            matches!(
                open_scs(std::path::Path::new(r"Z:\nope\base.scs")),
                Err(CompatError::ModNotMounted(_))
            ),
            "missing .scs must be ModNotMounted"
        );
    }
}
