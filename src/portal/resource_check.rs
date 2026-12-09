//! 启动资源检查：确认伴随包提供的 `shadow_occlusion.tobj` 是否可达。
//!
//! 需求 1.5：缺资源不阻止加载，只记 `MissingResource` 并继续；装了伴随包则该行不写。

use crate::archive::ArchiveSource;

/// 伴随包提供的目标 tobj 路径。
pub const COMPANION_TOBJ_PATH: &str = "vehicle/car/xmas_winterland/share/shadow_occlusion.tobj";

/// 资源检查结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceCheck {
    pub path: &'static str,
    pub present: bool,
}

impl ResourceCheck {
    /// 缺失时的日志明细；可达时返回 `None`（不写该行）。
    pub fn log_detail(&self) -> Option<String> {
        if self.present {
            None
        } else {
            Some(format!(
                "plugin={} reason=MissingResource path={} result=failed",
                crate::PLUGIN_NAME,
                self.path
            ))
        }
    }
}

/// 在给定归档源里检查目标 tobj 是否可达。
pub fn check_companion_resource(sources: &mut [&mut dyn ArchiveSource]) -> ResourceCheck {
    let present = sources
        .iter_mut()
        .any(|source| source.read_bytes(COMPANION_TOBJ_PATH).is_some());
    ResourceCheck {
        path: COMPANION_TOBJ_PATH,
        present,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    struct MemSource(HashMap<String, Vec<u8>>);
    impl ArchiveSource for MemSource {
        fn read_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
            self.0.get(path).cloned()
        }
        fn contains(&self, path: &str) -> bool {
            self.0.contains_key(path)
        }
    }

    #[test]
    fn installed_companion_writes_no_missing_resource_line() {
        let mut map = HashMap::new();
        map.insert(COMPANION_TOBJ_PATH.to_string(), b"tobj".to_vec());
        let mut source = MemSource(map);
        let mut sources: Vec<&mut dyn ArchiveSource> = vec![&mut source];
        let check = check_companion_resource(&mut sources);
        assert!(check.present);
        assert_eq!(check.log_detail(), None, "present resource must not log MissingResource");
    }

    #[test]
    fn missing_companion_logs_missing_resource_and_continues() {
        let mut source = MemSource(HashMap::new());
        let mut sources: Vec<&mut dyn ArchiveSource> = vec![&mut source];
        let check = check_companion_resource(&mut sources);
        assert!(!check.present);
        let detail = check.log_detail().expect("missing => log line");
        assert!(detail.contains("reason=MissingResource"), "{detail}");
        assert!(detail.contains(COMPANION_TOBJ_PATH), "{detail}");
    }

    #[test]
    fn real_generated_companion_zip_is_reachable() {
        // 已生成的伴随包（若存在）应能被识别为「已安装」。
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("dist/companion/ets2_xmas_portal_companion.zip");
        if !path.exists() {
            eprintln!("skip: companion zip not generated");
            return;
        }
        let mut zip = crate::archive::ZipArchive::open(&path).expect("open companion");
        let mut sources: Vec<&mut dyn ArchiveSource> = vec![&mut zip];
        let check = check_companion_resource(&mut sources);
        assert!(check.present, "generated companion should contain the tobj");
        assert_eq!(check.log_detail(), None);
    }
}
