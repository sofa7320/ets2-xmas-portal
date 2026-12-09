//! 传送界面/本地化缺口检查。
//!
//! 1.62 原版基版缺两样东西，导致门是空壳：
//!
//! 1. `ui/online/portal_teleport.sii`（门交互界面）——1.62 `base.scs` 里没有；
//! 2. 本地化键 `portal_pml`——`locale/en_gb/localization.sui` 里没有（同族的
//!    `portal_transport` 等都在）。
//!
//! 本模块在给定的一组归档源上检查这两处缺口，返回 [`UiPatchCheck`]；缺任何一项
//! 记 `UiPatchMissing` 并列出缺失项名。检查只读，不修改归档。
//!
//! # 覆盖文件的承载形态（两种都认）
//!
//! 1.62 引擎的本地化加载面只扫描 `/locale/%s/local.sii`、`/local.override.sii`、
//! `/local.steam.sii` 与 `local_module.{module_name}.sii`；`.sui` 是 `local.sii`
//! 内部 `@include` 的分片，不会被独立扫描。因此本插件的伴随 mod 用
//! `locale/<lang>/local_module.ets2_xmas_portal.sii` 承载键，而不是
//! `localization.sui`。
//!
//! 本检查同时认这两种承载形态：先找 `local_module.*`，再回退到 `localization.sui`。
//! 任一形态能用且含该键，即视为不缺；两种都缺才报缺键。这样旧的期望路径
//! （`localization.sui`）与实际产物（`local_module.*`）不再互相对不上。

use crate::archive::ArchiveSource;

/// 界面文件路径。
pub const UI_FILE: &str = "ui/online/portal_teleport.sii";
/// 需要补的本地化键。
pub const TEXT_KEY: &str = "portal_pml";
/// 需要检查的本地化语言。
pub const LOCALES: [&str; 2] = ["zh_cn", "en_gb"];
/// 本插件实际使用的承载文件名（模块名固定）。
pub const LOCAL_MODULE_FILE: &str = "local_module.ets2_xmas_portal.sii";
/// 引擎内建的分片文件名（作为兼容回退）。
pub const LEGACY_LOCALIZATION_FILE: &str = "localization.sui";

/// 检查结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiPatchCheck {
    /// `ui/online/portal_teleport.sii` 是否可达。
    pub ui_file_present: bool,
    /// 缺失项清单；每项是路径，键缺失写成 `路径:键名`。
    pub missing: Vec<String>,
}

impl UiPatchCheck {
    /// 是否有任何缺口。
    pub fn is_missing(&self) -> bool {
        !self.missing.is_empty()
    }

    /// 缺口错误码；无缺口返回 `None`。
    pub fn error_code(&self) -> Option<&'static str> {
        if self.is_missing() {
            Some("UiPatchMissing")
        } else {
            None
        }
    }

    /// 供 `event=scan` 日志用的明细；无缺口返回 `None`。
    pub fn log_detail(&self) -> Option<String> {
        if !self.is_missing() {
            return None;
        }
        Some(format!(
            "plugin={} reason=UiPatchMissing ui_file_present={} missing=[{}]",
            crate::PLUGIN_NAME,
            self.ui_file_present,
            self.missing.join(",")
        ))
    }
}

/// 在给定归档源上检查界面文件与本地化键。
///
/// 源按顺序尝试（通常先 mod、后基版）；任一源能提供即视为存在。
pub fn check_portal_ui(sources: &mut [&mut dyn ArchiveSource]) -> UiPatchCheck {
    let ui_file_present = read_from(sources, UI_FILE).is_some();
    let mut missing = Vec::new();
    if !ui_file_present {
        missing.push(UI_FILE.to_string());
    }
    for locale in LOCALES {
        // 先找本插件实际写入的 `local_module.*`，再回退到引擎内建的
        // `localization.sui`。两种承载形态任一含该键即视为不缺。
        let candidates = [
            format!("locale/{locale}/{LOCAL_MODULE_FILE}"),
            format!("locale/{locale}/{LEGACY_LOCALIZATION_FILE}"),
        ];
        let mut found_with_key = false;
        // 优先记录「文件在、键不在」这种更精确的原因；只有全部文件都不在时，
        // 才记「文件缺失」，但仍带上键名，方便日志直接看出缺的是哪个键。
        let mut blank_reason: Option<String> = None;
        let mut absent_reason: Option<String> = None;
        for path in candidates {
            match read_from(sources, &path) {
                Some(bytes) => {
                    let text = String::from_utf8_lossy(&bytes);
                    if text_contains_key(&text, TEXT_KEY) {
                        found_with_key = true;
                        break;
                    } else if blank_reason.is_none() {
                        blank_reason = Some(format!("{path}:{TEXT_KEY}"));
                    }
                }
                None => {
                    if absent_reason.is_none() {
                        absent_reason = Some(format!("{path}:{TEXT_KEY}"));
                    }
                }
            }
        }
        if !found_with_key {
            missing.push(
                blank_reason
                    .or(absent_reason)
                    .unwrap_or_else(|| format!("locale/{locale}/{LOCAL_MODULE_FILE}:{TEXT_KEY}")),
            );
        }
    }
    UiPatchCheck {
        ui_file_present,
        missing,
    }
}

fn read_from(sources: &mut [&mut dyn ArchiveSource], path: &str) -> Option<Vec<u8>> {
    for source in sources.iter_mut() {
        if let Some(bytes) = source.read_bytes(path) {
            return Some(bytes);
        }
    }
    None
}

/// 判断本地化文本是否含某个键（按 `key:` 令牌或裸 token 匹配）。
fn text_contains_key(text: &str, key: &str) -> bool {
    if text.contains(&format!("{key}:")) {
        return true;
    }
    // 兼容带引号键名或其它分隔。
    text.contains(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Archive;
    use std::collections::HashMap;
    use std::path::PathBuf;

    /// 一个内存里的假归档源，方便构造缺口/齐全两种场景。
    struct MemSource(HashMap<String, Vec<u8>>);
    impl ArchiveSource for MemSource {
        fn read_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
            self.0.get(path).cloned()
        }
        fn contains(&self, path: &str) -> bool {
            self.0.contains_key(path)
        }
    }

    /// 可选的游戏安装目录：由环境变量 `ETS2_TEST_GAME_DIR` 指定。
    fn game_archive(name: &str) -> Option<PathBuf> {
        let root = PathBuf::from(std::env::var_os("ETS2_TEST_GAME_DIR")?);
        let path = root.join(name);
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    #[test]
    fn complete_ui_has_no_missing_items() {
        let mut map = HashMap::new();
        map.insert(UI_FILE.to_string(), b"ui".to_vec());
        map.insert(
            "locale/zh_cn/localization.sui".to_string(),
            "portal_pml: \"按 E\"".as_bytes().to_vec(),
        );
        map.insert(
            "locale/en_gb/localization.sui".to_string(),
            b"portal_pml: \"Press E\"".to_vec(),
        );
        let mut source = MemSource(map);
        let mut sources: Vec<&mut dyn ArchiveSource> = vec![&mut source];
        let check = check_portal_ui(&mut sources);
        assert!(check.ui_file_present);
        assert!(!check.is_missing(), "{check:?}");
        assert_eq!(check.error_code(), None);
    }

    #[test]
    fn missing_ui_and_key_reports_uipatchmissing() {
        let mut map = HashMap::new();
        // 无 UI 文件；en_gb 缺 portal_pml；zh_cn 缺整份文件。
        map.insert(
            "locale/en_gb/localization.sui".to_string(),
            b"portal_transport: \"transport\"\nset_navigation_to_portal: \"x\"".to_vec(),
        );
        let mut source = MemSource(map);
        let mut sources: Vec<&mut dyn ArchiveSource> = vec![&mut source];
        let check = check_portal_ui(&mut sources);
        assert!(!check.ui_file_present);
        assert!(check.is_missing());
        assert_eq!(check.error_code(), Some("UiPatchMissing"));
        assert!(check.missing.iter().any(|m| m == UI_FILE));
        assert!(check
            .missing
            .iter()
            .any(|m| m.contains("locale/en_gb/") && m.contains("portal_pml")));
        assert!(check
            .missing
            .iter()
            .any(|m| m.contains("locale/zh_cn/")));
        let detail = check.log_detail().expect("log detail");
        assert!(detail.contains("reason=UiPatchMissing"), "{detail}");
    }

    #[test]
    fn local_module_carrier_satisfies_the_text_key_check() {
        // 实际产物用 `local_module.ets2_xmas_portal.sii` 承载键。若检查只认
        // `localization.sui`，装了伴随 mod 也会误报缺键。
        let mut map = HashMap::new();
        map.insert(UI_FILE.to_string(), b"ui".to_vec());
        for locale in LOCALES {
            map.insert(
                format!("locale/{locale}/{LOCAL_MODULE_FILE}"),
                format!("key[]: \"{TEXT_KEY}\"\nval[]: \"x\"").into_bytes(),
            );
        }
        let mut source = MemSource(map);
        let mut sources: Vec<&mut dyn ArchiveSource> = vec![&mut source];
        let check = check_portal_ui(&mut sources);
        assert!(check.ui_file_present);
        assert!(
            !check.is_missing(),
            "local_module carrier must satisfy the key check: {check:?}"
        );
    }

    #[test]
    fn legacy_localization_sui_is_still_accepted_as_fallback() {
        // 兼容旧承载形态：只有 localization.sui 且含键时也应判为不缺。
        let mut map = HashMap::new();
        map.insert(UI_FILE.to_string(), b"ui".to_vec());
        for locale in LOCALES {
            map.insert(
                format!("locale/{locale}/{LEGACY_LOCALIZATION_FILE}"),
                format!("key[]: \"{TEXT_KEY}\"\nval[]: \"x\"").into_bytes(),
            );
        }
        let mut source = MemSource(map);
        let mut sources: Vec<&mut dyn ArchiveSource> = vec![&mut source];
        let check = check_portal_ui(&mut sources);
        assert!(!check.is_missing(), "legacy carrier must still be accepted: {check:?}");
    }

    #[test]
    fn real_162_base_is_missing_ui_file_and_en_key() {
        // 在真实 1.62 基版上判定「文件缺失 + 键缺失」两条都为真。
        let (Some(base), Some(locale)) = (game_archive("base.scs"), game_archive("locale.scs"))
        else {
            eprintln!("skip: base.scs/locale.scs not present");
            return;
        };
        let mut base = Archive::open(&base).expect("open base.scs");
        let mut locale = Archive::open(&locale).expect("open locale.scs");
        let mut sources: Vec<&mut dyn ArchiveSource> = vec![&mut base, &mut locale];
        let check = check_portal_ui(&mut sources);
        // 文件缺失为真。
        assert!(!check.ui_file_present, "1.62 base.scs should lack portal_teleport.sii");
        // 键缺失为真（en_gb 有 portal_transport 但没有 portal_pml）。
        assert!(
            check
                .missing
                .iter()
                .any(|m| m.contains("locale/en_gb/") && m.contains("portal_pml")),
            "en_gb should miss portal_pml: {:?}",
            check.missing
        );
        assert!(check.is_missing());
    }
}
