//! 传送界面与本地化文本提供者。
//!
//! * `lookup("ui/online/portal_teleport.sii")`：返回界面字节。伴随 mod 优先，
//!   没有就用 release 版编进 DLL 的内置回退（1.57 原版 `portal_teleport.sii`，
//!   1500 字节）。
//! * `text("portal_pml")`：按语言回退——`zh_cn`（及 `zh*`）给中文，其余给英文；
//!   一份缺了就用另一份，不联网。

use crate::archive::ArchiveSource;
use crate::data_model::UiPatch;

/// 界面文件路径。
pub const UI_PATH: &str = "ui/online/portal_teleport.sii";
/// 需要的本地化键。
pub const TEXT_KEY: &str = "portal_pml";

/// 1.57 原版 `portal_teleport.sii` 内置回退（release 编进 DLL）。
pub const EMBEDDED_PORTAL_TELEPORT: &[u8] =
    include_bytes!("../../data/ui/portal_teleport.sii");

/// 界面字节来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchSource {
    /// 伴随资源包提供。
    Companion,
    /// 编进 DLL 的内置回退。
    Embedded,
}

/// 传送界面/文本提供者。
#[derive(Debug, Clone)]
pub struct UiProvider {
    patch: UiPatch,
    ui_bytes: Vec<u8>,
    source: PatchSource,
    language: String,
}

impl UiProvider {
    /// 构造：伴随 mod 能提供界面字节就优先用，否则用内置回退。默认语言 `en_gb`。
    pub fn new(patch: UiPatch, companion: Option<&mut dyn ArchiveSource>) -> Self {
        let (ui_bytes, source) = match companion {
            Some(source) => match source.read_bytes(UI_PATH) {
                Some(bytes) if !bytes.is_empty() => (bytes, PatchSource::Companion),
                _ => (EMBEDDED_PORTAL_TELEPORT.to_vec(), PatchSource::Embedded),
            },
            None => (EMBEDDED_PORTAL_TELEPORT.to_vec(), PatchSource::Embedded),
        };
        Self {
            patch,
            ui_bytes,
            source,
            language: "en_gb".to_string(),
        }
    }

    /// 设置默认语言（供 `text(key)` 使用）。
    pub fn with_language(mut self, language: &str) -> Self {
        self.language = language.to_string();
        self
    }

    /// 界面字节来自哪里。
    pub fn source(&self) -> PatchSource {
        self.source
    }

    /// 按路径取界面字节；只有 `UI_PATH` 有内容。
    pub fn lookup(&self, path: &str) -> Option<Vec<u8>> {
        if path == UI_PATH {
            Some(self.ui_bytes.clone())
        } else {
            None
        }
    }

    /// 当前语言的文本（走 [`Self::text_for`]）。
    pub fn text(&self, key: &str) -> Option<String> {
        let language = self.language.clone();
        self.text_for(&language, key)
    }

    /// 指定语言的文本：`zh*` → 中文，其余 → 英文；一份缺用另一份兜底。
    pub fn text_for(&self, locale: &str, key: &str) -> Option<String> {
        if key != TEXT_KEY {
            return None;
        }
        let primary = if locale.to_ascii_lowercase().starts_with("zh") {
            "zh_cn"
        } else {
            "en_gb"
        };
        let secondary = if primary == "zh_cn" { "en_gb" } else { "zh_cn" };
        for loc in [primary, secondary] {
            if let Some(value) = self
                .patch
                .texts
                .get(loc)
                .and_then(|table| table.get(key))
            {
                return Some(value.clone());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_model::{UiPatch, UiPatchFile};
    use crate::hash_sha256::sha256_hex;
    use std::collections::BTreeMap;

    fn texts() -> BTreeMap<String, BTreeMap<String, String>> {
        let mut texts = BTreeMap::new();
        let mut zh = BTreeMap::new();
        zh.insert("portal_pml".to_string(), "按 E 通过传送门".to_string());
        texts.insert("zh_cn".to_string(), zh);
        let mut en = BTreeMap::new();
        en.insert(
            "portal_pml".to_string(),
            "Press E to travel through the portal".to_string(),
        );
        texts.insert("en_gb".to_string(), en);
        texts
    }

    fn patch() -> UiPatch {
        let bytes = EMBEDDED_PORTAL_TELEPORT;
        UiPatch {
            schema: 1,
            files: vec![UiPatchFile {
                path: UI_PATH.to_string(),
                bytes: bytes.len() as u64,
                sha256: sha256_hex(bytes),
            }],
            texts: texts(),
        }
    }

    struct MemSource(Vec<u8>);
    impl ArchiveSource for MemSource {
        fn read_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
            if path == UI_PATH {
                Some(self.0.clone())
            } else {
                None
            }
        }
        fn contains(&self, path: &str) -> bool {
            path == UI_PATH
        }
    }

    #[test]
    fn embedded_fallback_is_1500_bytes_and_hash_matches_patch() {
        assert_eq!(EMBEDDED_PORTAL_TELEPORT.len(), 1500);
        // 和生成的 data/ui-patch.json 记录的 sha256 一致（测试用编译期嵌入的字节）。
        if let Ok(patch) = serde_json::from_slice::<UiPatch>(crate::testdata::UI_PATCH_JSON) {
            assert_eq!(patch.files.len(), 1);
            assert_eq!(
                patch.files[0].sha256,
                sha256_hex(EMBEDDED_PORTAL_TELEPORT),
                "embedded bytes must match recorded ui-patch sha256"
            );
        }
        let provider = UiProvider::new(patch(), None);
        assert_eq!(provider.source(), PatchSource::Embedded);
        assert_eq!(provider.lookup(UI_PATH).unwrap().len(), 1500);
    }

    #[test]
    fn text_hit_for_zh_and_en() {
        let provider = UiProvider::new(patch(), None);
        // 命中：zh_cn → 中文。
        assert_eq!(provider.text_for("zh_cn", TEXT_KEY).as_deref(), Some("按 E 通过传送门"));
        // 命中：en_gb → 英文。
        assert_eq!(
            provider.text_for("en_gb", TEXT_KEY).as_deref(),
            Some("Press E to travel through the portal")
        );
        // zh_CN 大写/区域变体也走中文。
        assert_eq!(provider.text_for("zh_TW", TEXT_KEY).as_deref(), Some("按 E 通过传送门"));
    }

    #[test]
    fn text_fallback_for_other_languages_is_english() {
        let provider = UiProvider::new(patch(), None);
        // 非 zh 语言 → 英文回退。
        assert_eq!(
            provider.text_for("de_de", TEXT_KEY).as_deref(),
            Some("Press E to travel through the portal")
        );
        // 未知键 → None。
        assert_eq!(provider.text_for("zh_cn", "other_key"), None);
        // 默认语言 en_gb 时 text() 给英文。
        assert_eq!(
            provider.text(TEXT_KEY).as_deref(),
            Some("Press E to travel through the portal")
        );
        assert_eq!(
            provider.clone().with_language("zh_cn").text(TEXT_KEY).as_deref(),
            Some("按 E 通过传送门")
        );
    }

    #[test]
    fn companion_bytes_take_priority_over_embedded() {
        let companion_bytes = b"SiiNunit\n{\n// companion-provided ui\n}\n".to_vec();
        let mut companion = MemSource(companion_bytes.clone());
        let provider = UiProvider::new(patch(), Some(&mut companion));
        assert_eq!(provider.source(), PatchSource::Companion);
        assert_eq!(provider.lookup(UI_PATH).unwrap(), companion_bytes);
    }

    #[test]
    fn unknown_path_returns_none() {
        let provider = UiProvider::new(patch(), None);
        assert!(provider.lookup("ui/online/other.sii").is_none());
    }
}
