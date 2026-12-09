//! 伴随资源包生成：补齐 mod 缺失的 `shadow_occlusion.tobj`、本地化文本与传送门 UI。
//!
//! 产出包固定 5 个条目：
//!
//! * `manifest.sii`（清单）
//! * `vehicle/car/xmas_winterland/share/shadow_occlusion.tobj`（阴影贴图替代）
//! * `ui/online/portal_teleport.sii`（1.57 原版界面）
//! * `locale/zh_cn/local_module.ets2_xmas_portal.sii`（只含 `portal_pml` 一个键）
//! * `locale/en_gb/local_module.ets2_xmas_portal.sii`（同上）
//!
//! # 为什么重新提供 `ui/online/portal_teleport.sii`（情形 A'）
//!
//! 实测确认：该 UI 是「引擎肯执行原生传送」的**前提**——去掉它，门旁只弹提示、
//! 按 Enter 不传送。所以必须保留它让引擎传送；崩溃则由插件在初始化时对
//! `eurotrucks2.exe+0x1012cf1` 打「跳过越界断言」补丁消除（见 `src/portal/code_patch.rs`
//! 与 `research/fix-axis-assert-skip.md`）。二者缺一不可。
//!
//! # 界面字节与文本的来源
//!
//! `data\ui\portal_teleport.sii` 与 `data\ui-patch.json` 在**编译期**
//! 用 `include_bytes!` 嵌入本二进制：生成器不依赖运行时的源码目录。写入前逐项校验
//! `ui-patch.json` 声明的 `bytes` 与 `sha256`，不符即返回 `Err`。
//!
//! 生成完全确定性：store 方法、固定时间戳、条目按名字排序 → 连跑两次字节一致。

use std::path::Path;

use crate::archive::zipfs::ZipArchive;
use crate::archive::zipwrite::build_store_zip;
use crate::data_model::UiPatch;
use crate::hash_sha256::sha256_hex;

/// 目标路径（伴随包内）。
pub const COMPANION_TOBJ_PATH: &str = "vehicle/car/xmas_winterland/share/shadow_occlusion.tobj";
/// 基版来源路径（仅记录，实际不可逐字节读取，见文件头说明）。
pub const BASE_TOBJ_PATH: &str = "vehicle/ai/share/shadow_occlusion.tobj";
/// 用作 tobj 头部模板的 mod 内 `.tobj`（store 方法，可读）。
pub const TOBJ_TEMPLATE_PATH: &str = "material/ui/map/portal_ico.tobj";
/// 替代纹理引用的 dds（mod 内已存在）。
pub const SUBSTITUTE_TEXTURE: &str = "/material/ui/map/portal_ico.dds";
/// tobj 头长度（路径从第 48 字节开始，NUL 结尾）。
pub const TOBJ_HEADER_LEN: usize = 48;
/// 伴随包清单路径。
pub const COMPANION_MANIFEST_PATH: &str = "manifest.sii";
/// 伴随包内传送门界面路径。
pub const COMPANION_UI_PATH: &str = "ui/online/portal_teleport.sii";
/// 中文最小覆盖文件（只含 `portal_pml`）。
pub const COMPANION_LOCALE_ZH_PATH: &str = "locale/zh_cn/local_module.ets2_xmas_portal.sii";
/// 英文最小覆盖文件（只含 `portal_pml`）。
pub const COMPANION_LOCALE_EN_PATH: &str = "locale/en_gb/local_module.ets2_xmas_portal.sii";
/// 需要的本地化键。
pub const TEXT_KEY: &str = "portal_pml";

/// 取界面声明与界面字节；本机未准备资产时返回带指引的错误。
///
/// 仓库不携带这两份文件（版权归 SCS Software），需使用者按 `docs/ASSETS.md` 自行
/// 从合法持有的游戏归档中提取。缺失时生成器**报错而不是产出残缺包**。
pub fn embedded_ui_inputs() -> Result<(&'static [u8], &'static [u8]), String> {
    let patch = crate::assets::ui_patch_json().ok_or_else(|| {
        format!(
            "缺本地资产 ui-patch.json（未提供：{}）。见 docs/ASSETS.md",
            crate::assets::missing().join(", ")
        )
    })?;
    let ui = crate::assets::portal_teleport_sii().ok_or_else(|| {
        format!(
            "缺本地资产 ui/portal_teleport.sii（未提供：{}）。见 docs/ASSETS.md",
            crate::assets::missing().join(", ")
        )
    })?;
    Ok((patch, ui))
}

/// 生成结果：每个条目的路径、字节数、SHA-256，以及总字节数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionReport {
    pub entries: Vec<(String, usize, String)>,
    pub total_bytes: usize,
}

/// 生成时用到的四段资源字节。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionPayload {
    pub tobj: Vec<u8>,
    pub ui: Vec<u8>,
    pub text_zh: Vec<u8>,
    pub text_en: Vec<u8>,
}

/// 构造 `manifest.sii` 内容。`package_version` 与 mod 同值，类别 map。
pub fn companion_manifest(package_version: &str) -> String {
    format!(
        "SiiNunit\n{{\nmod_package : .latest\n\t{{\n\t\tpackage_version: \"{package_version}\"\n\n\t\tauthor: \"ets2_xmas_portal\"\n\n\t\tcategory[]: \"map\"\n\t}}\n}}\n"
    )
}

/// 解析 `ui-patch.json` 字节。
pub fn parse_ui_patch(bytes: &[u8]) -> Result<UiPatch, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("ui-patch.json 解析失败：{e}"))
}

/// 校验界面字节与 `ui-patch.json` 声明一致：长度 + SHA-256。不符返回 `Err`。
pub fn validated_ui_bytes(patch: &UiPatch, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let file = patch
        .files
        .iter()
        .find(|file| file.path == COMPANION_UI_PATH)
        .ok_or_else(|| format!("ui-patch.json 未声明 {}", COMPANION_UI_PATH))?;
    if bytes.len() as u64 != file.bytes {
        return Err(format!(
            "界面字节长度不符：声明 {}，实际 {}",
            file.bytes,
            bytes.len()
        ));
    }
    let actual = sha256_hex(bytes);
    if actual != file.sha256 {
        return Err(format!(
            "界面 SHA-256 不符：声明 {}，实际 {}",
            file.sha256, actual
        ));
    }
    Ok(bytes.to_vec())
}

/// 取中英两份 `portal_pml` 文本。任一缺失或为空返回 `Err`。
pub fn locale_texts(patch: &UiPatch) -> Result<(String, String), String> {
    let lookup = |locale: &str| {
        patch
            .texts
            .get(locale)
            .and_then(|table| table.get(TEXT_KEY))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let zh = lookup("zh_cn").ok_or_else(|| format!("缺中文文本 {TEXT_KEY}"))?;
    let en = lookup("en_gb").ok_or_else(|| format!("缺英文文本 {TEXT_KEY}"))?;
    Ok((zh, en))
}

/// 由一条文本拼出最小覆盖文件字节。文件只声明 `portal_pml` 一个键。
pub fn build_locale_sii(text: &str) -> Vec<u8> {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "SiiNunit\n{{\nlocalization_db : .localization\n{{\n\tkey[]: \"{TEXT_KEY}\"\n\tval[]: \"{escaped}\"\n}}\n}}\n"
    )
    .into_bytes()
}

/// 由一份 tobj 模板（≥48 字节）与纹理路径拼出一份合法 tobj。
pub fn substitute_tobj(template: &[u8], texture_path: &str) -> Result<Vec<u8>, String> {
    if template.len() < TOBJ_HEADER_LEN {
        return Err(format!(
            "tobj 模板太短（{} < {TOBJ_HEADER_LEN}）",
            template.len()
        ));
    }
    let mut out = template[..TOBJ_HEADER_LEN].to_vec();
    let path = texture_path.trim_start_matches('\\');
    out.extend_from_slice(path.as_bytes());
    out.push(0); // NUL 结尾
    Ok(out)
}

/// 从 mod zip 读取 tobj 模板，生成替代 tobj 字节。
pub fn build_substitute_tobj(mod_zip: &Path) -> Result<Vec<u8>, String> {
    let mut archive = ZipArchive::open(mod_zip).map_err(|e| format!("打开 mod zip 失败：{e}"))?;
    let template = archive
        .read(TOBJ_TEMPLATE_PATH)
        .ok_or_else(|| format!("mod 里缺模板 {TOBJ_TEMPLATE_PATH}"))?;
    substitute_tobj(&template, SUBSTITUTE_TEXTURE)
}

/// 用给定四段字节生成伴随包 zip 字节。`package_version` 与 mod 同值。
pub fn build_companion_zip(payload: &CompanionPayload, package_version: &str) -> Vec<u8> {
    let entries = vec![
        (COMPANION_TOBJ_PATH.to_string(), payload.tobj.clone()),
        (COMPANION_UI_PATH.to_string(), payload.ui.clone()),
        (COMPANION_LOCALE_ZH_PATH.to_string(), payload.text_zh.clone()),
        (COMPANION_LOCALE_EN_PATH.to_string(), payload.text_en.clone()),
        (
            COMPANION_MANIFEST_PATH.to_string(),
            companion_manifest(package_version).into_bytes(),
        ),
    ];
    build_store_zip(&entries)
}

/// 汇总 zip 里各条目的路径、字节数与 SHA-256。
pub fn report_entries(zip: &[u8]) -> Result<CompanionReport, String> {
    let dir = std::env::temp_dir().join(format!("ets2xp_companion_report_{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("report.zip");
    std::fs::write(&path, zip).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::open(&path).map_err(|e| format!("读回伴随包失败：{e}"))?;
    let mut entries = Vec::new();
    for name in archive.entry_names() {
        let bytes = archive
            .read(&name)
            .ok_or_else(|| format!("读回条目失败：{name}"))?;
        entries.push((name, bytes.len(), sha256_hex(&bytes)));
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(CompanionReport {
        entries,
        total_bytes: zip.len(),
    })
}

/// 从 mod zip 生成伴随包并在 `out_zip` 落盘，返回条目报告。
pub fn generate_companion(
    mod_zip: &Path,
    package_version: &str,
    out_zip: &Path,
) -> Result<CompanionReport, String> {
    let (patch_bytes, ui_bytes) = embedded_ui_inputs()?;
    let patch = parse_ui_patch(patch_bytes)?;
    let ui = validated_ui_bytes(&patch, ui_bytes)?;
    let (zh, en) = locale_texts(&patch)?;
    let payload = CompanionPayload {
        tobj: build_substitute_tobj(mod_zip)?,
        ui,
        text_zh: build_locale_sii(&zh),
        text_en: build_locale_sii(&en),
    };
    let zip = build_companion_zip(&payload, package_version);
    if let Some(dir) = out_zip.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(out_zip, &zip).map_err(|e| e.to_string())?;
    report_entries(&zip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_model::UiPatchFile;
    use std::collections::BTreeMap;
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

    /// 由本机自备的 `ui-patch.json` 与 `ui/portal_teleport.sii` 造出正常载荷；
    /// mod zip 不在时用一段占位 tobj（其余用例不需要读 mod）。资产缺失返回 `None`。
    fn payload() -> Option<CompanionPayload> {
        let (patch_bytes, ui_bytes) = embedded_ui_inputs().ok()?;
        let patch = parse_ui_patch(patch_bytes).expect("parse embedded ui-patch");
        let ui = validated_ui_bytes(&patch, ui_bytes).expect("validate embedded ui");
        let (zh, en) = locale_texts(&patch).expect("embedded texts");
        let tobj = match mod_zip() {
            Some(zip) => build_substitute_tobj(&zip).expect("build substitute tobj"),
            None => vec![0x11u8; TOBJ_HEADER_LEN + 4],
        };
        Some(CompanionPayload {
            tobj,
            ui,
            text_zh: build_locale_sii(&zh),
            text_en: build_locale_sii(&en),
        })
    }

    /// 统一处理「本机未准备资产」：打印跳过原因并返回 `None`。
    fn payload_or_skip(test: &str) -> Option<CompanionPayload> {
        match payload() {
            Some(payload) => Some(payload),
            None => {
                eprintln!("skip {test}: local assets not prepared; see docs/ASSETS.md");
                None
            }
        }
    }

    /// 计数覆盖文件里 `key[]` 的出现次数（每个文件只允许 1 个键）。
    fn key_count(bytes: &[u8]) -> usize {
        String::from_utf8_lossy(bytes).matches("key[]:").count()
    }

    #[test]
    fn substitute_tobj_is_well_formed() {
        let template = vec![0xABu8; TOBJ_HEADER_LEN + 10];
        let tobj = substitute_tobj(&template, "/material/ui/map/portal_ico.dds").unwrap();
        assert_eq!(&tobj[..TOBJ_HEADER_LEN], &template[..TOBJ_HEADER_LEN]);
        assert!(tobj.ends_with(b"/material/ui/map/portal_ico.dds\0"));
        assert!(substitute_tobj(&[0u8; 10], "/x.dds").is_err());
    }

    #[test]
    fn companion_is_deterministic_and_contains_required_files() {
        let Some(payload) = payload_or_skip("companion_is_deterministic") else {
            return;
        };
        let zip1 = build_companion_zip(&payload, "1.57");
        let zip2 = build_companion_zip(&payload, "1.57");
        assert_eq!(zip1, zip2, "two builds must be byte-identical");

        let dir = std::env::temp_dir().join(format!("ets2xp_companion_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p1 = dir.join("c1.zip");
        let p2 = dir.join("c2.zip");
        std::fs::write(&p1, &zip1).unwrap();
        std::fs::write(&p2, &zip2).unwrap();
        let h1 = sha256_hex(&std::fs::read(&p1).unwrap());
        let h2 = sha256_hex(&std::fs::read(&p2).unwrap());
        assert_eq!(h1, h2, "two on-disk companion builds must hash the same");

        // 条目集合恒为 5 项，含界面与两份覆盖文件。
        let mut archive = ZipArchive::open(&p1).expect("open companion zip");
        assert_eq!(archive.len(), 5, "companion entry set is exactly five");
        for path in [
            COMPANION_TOBJ_PATH,
            COMPANION_UI_PATH,
            COMPANION_LOCALE_ZH_PATH,
            COMPANION_LOCALE_EN_PATH,
            COMPANION_MANIFEST_PATH,
        ] {
            assert!(archive.contains(path), "missing {path}");
        }
        let manifest = archive.read_text(COMPANION_MANIFEST_PATH).unwrap();
        assert!(manifest.contains("package_version: \"1.57\""), "{manifest}");
        assert!(manifest.contains("category[]: \"map\""), "{manifest}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn companion_ships_portal_ui_for_engine_teleport() {
        // 情形 A'：必须提供 portal UI，引擎才会执行原生传送；崩溃由插件补丁消除。
        let Some(payload) = payload_or_skip("companion_ships_portal_ui") else {
            return;
        };
        let zip = build_companion_zip(&payload, "1.57");
        let dir = std::env::temp_dir().join(format!("ets2xp_has_ui_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.zip");
        std::fs::write(&path, &zip).unwrap();
        let mut archive = ZipArchive::open(&path).expect("open");
        assert!(
            archive.contains(COMPANION_UI_PATH),
            "companion MUST ship {COMPANION_UI_PATH} so the engine teleports"
        );
        let ui = archive.read(COMPANION_UI_PATH).unwrap();
        // 长度不写死：只要求与本地资产一致（换行转换会改变字节数）。
        let local = crate::assets::portal_teleport_sii().expect("payload came from local assets");
        assert_eq!(ui.len(), local.len());
        assert_eq!(sha256_hex(&ui), sha256_hex(local));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 本机自备的界面声明与字节；缺失时打印跳过原因并返回 `None`。
    fn ui_inputs_or_skip(test: &str) -> Option<(&'static [u8], &'static [u8])> {
        match embedded_ui_inputs() {
            Ok(inputs) => Some(inputs),
            Err(_) => {
                eprintln!("skip {test}: local assets not prepared; see docs/ASSETS.md");
                None
            }
        }
    }

    #[test]
    fn companion_ui_bytes_match_declared_bytes_and_hash() {
        let Some((patch_bytes, ui_bytes)) = ui_inputs_or_skip("companion_ui_bytes_match") else {
            return;
        };
        let patch = parse_ui_patch(patch_bytes).unwrap();
        let ui = validated_ui_bytes(&patch, ui_bytes).unwrap();
        // 只断言「与声明自洽」，不写死长度或哈希前缀：原件在不同换行转换下字节不同。
        assert_eq!(ui.len() as u64, patch.files[0].bytes);
        assert_eq!(sha256_hex(&ui), patch.files[0].sha256);
        let mut bad = ui.clone();
        bad[100] ^= 0xFF;
        assert!(validated_ui_bytes(&patch, &bad).is_err());
        assert!(validated_ui_bytes(&patch, &ui[..ui.len() - 1]).is_err());
    }

    #[test]
    fn companion_locale_files_hold_exactly_one_key_each() {
        let Some(payload) = payload_or_skip("companion_locale_files") else {
            return;
        };
        assert_eq!(key_count(&payload.text_zh), 1);
        assert_eq!(key_count(&payload.text_en), 1);
        let zh = String::from_utf8(payload.text_zh.clone()).unwrap();
        let en = String::from_utf8(payload.text_en.clone()).unwrap();
        assert!(zh.contains("按 E 通过传送门"), "{zh}");
        assert!(
            en.contains("Press E to travel through the portal"),
            "{en}"
        );
        assert!(!zh.contains("other_key"));
    }

    #[test]
    fn generator_rejects_missing_text_in_either_language() {
        let Some((patch_bytes, _ui)) = ui_inputs_or_skip("generator_rejects_missing_text") else {
            return;
        };
        let patch = parse_ui_patch(patch_bytes).unwrap();
        let mut no_zh = patch.clone();
        no_zh.texts.remove("zh_cn");
        assert!(locale_texts(&no_zh).is_err());
        let mut no_en = patch.clone();
        no_en.texts.remove("en_gb");
        assert!(locale_texts(&no_en).is_err());
        let mut empty = patch.clone();
        empty
            .texts
            .get_mut("zh_cn")
            .unwrap()
            .insert(TEXT_KEY.to_string(), "   ".to_string());
        assert!(locale_texts(&empty).is_err());
    }

    #[test]
    fn generator_rejects_ui_hash_mismatch() {
        let Some((patch_bytes, ui_bytes)) = ui_inputs_or_skip("generator_rejects_ui_hash_mismatch")
        else {
            return;
        };
        let patch = parse_ui_patch(patch_bytes).unwrap();
        let real_len = ui_bytes.len() as u64;
        let mut lying = patch.clone();
        lying.files = vec![UiPatchFile {
            path: COMPANION_UI_PATH.to_string(),
            bytes: real_len,
            sha256: "00".repeat(32),
        }];
        assert!(validated_ui_bytes(&lying, ui_bytes).is_err());

        let mut wrong_len = patch;
        wrong_len.files = vec![UiPatchFile {
            path: COMPANION_UI_PATH.to_string(),
            bytes: real_len - 1,
            sha256: sha256_hex(ui_bytes),
        }];
        assert!(validated_ui_bytes(&wrong_len, ui_bytes).is_err());
    }

    #[test]
    fn locale_sii_layout_is_parseable_shape() {
        let bytes = build_locale_sii("Press E to travel through the portal");
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("SiiNunit"), "{text}");
        assert!(text.contains("localization_db : .localization"), "{text}");
        assert!(text.contains("key[]: \"portal_pml\""), "{text}");
        let quoted = build_locale_sii(r#"a "quoted" \ path"#);
        let quoted = String::from_utf8(quoted).unwrap();
        assert!(quoted.contains(r#"a \"quoted\" \\ path"#), "{quoted}");
    }

    #[test]
    fn unused_text_table_does_not_leak_into_zip() {
        let Some((patch_bytes, _ui)) = ui_inputs_or_skip("unused_text_table") else {
            return;
        };
        let mut patch = parse_ui_patch(patch_bytes).unwrap();
        patch
            .texts
            .get_mut("zh_cn")
            .unwrap()
            .insert("extra_key".to_string(), "不该出现".to_string());
        let (zh, _en) = locale_texts(&patch).unwrap();
        let file = build_locale_sii(&zh);
        assert!(!String::from_utf8_lossy(&file).contains("extra_key"));
        let _ = BTreeMap::<String, String>::new();
    }

    // ---- 属性测试 ----

    use proptest::prelude::*;

    fn any_text() -> impl Strategy<Value = String> {
        proptest::collection::vec(0x20u8..0x7E, 1..40)
            .prop_map(|bytes| String::from_utf8_lossy(&bytes).to_string())
    }

    proptest! {
        /// 属性 1：伴随 mod 内容确定性。两次生成字节相同，条目集合恒为 5 项且含 UI。
        #[test]
        fn prop_companion_content_is_deterministic(
            zh in any_text(),
            en in any_text(),
        ) {
            let payload = CompanionPayload {
                tobj: vec![0x22u8; TOBJ_HEADER_LEN + 8],
                // 资产缺失时用合成字节：本条属性只关心 zip 结构确定性，不关心界面内容。
                ui: crate::assets::portal_teleport_sii()
                    .map(<[u8]>::to_vec)
                    .unwrap_or_else(|| b"SiiNunit\n{\n}\n".to_vec()),
                text_zh: build_locale_sii(&zh),
                text_en: build_locale_sii(&en),
            };
            let zip1 = build_companion_zip(&payload, "1.57");
            let zip2 = build_companion_zip(&payload, "1.57");
            prop_assert_eq!(&zip1, &zip2, "two builds must be byte-identical");

            let dir = std::env::temp_dir()
                .join(format!("ets2xp_prop1_{}_{}", std::process::id(), zh.len()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("p.zip");
            std::fs::write(&path, &zip1).unwrap();
            let archive = ZipArchive::open(&path).expect("open built zip");
            prop_assert_eq!(archive.len(), 5, "entry set is exactly five");
            let names = archive.entry_names();
            for expected in [
                COMPANION_TOBJ_PATH,
                COMPANION_UI_PATH,
                COMPANION_LOCALE_ZH_PATH,
                COMPANION_LOCALE_EN_PATH,
                COMPANION_MANIFEST_PATH,
            ] {
                prop_assert!(names.iter().any(|n| n == expected), "missing {expected}");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// 属性 2：界面字节与 `ui-patch.json` 声明一致；任一改动即被拒。
        /// 本机未准备资产时无法断言真实字节，跳过该属性。
        #[test]
        fn prop_ui_bytes_match_declared(
            flip_index in 0usize..4096,
            flip_mask in 1u8..=255u8,
        ) {
            let Ok((patch_bytes, ui_bytes)) = embedded_ui_inputs() else {
                eprintln!("skip prop_ui_bytes_match_declared: local assets not prepared");
                return Ok(());
            };
            let patch = parse_ui_patch(patch_bytes).unwrap();
            let ok = validated_ui_bytes(&patch, ui_bytes);
            prop_assert!(ok.is_ok(), "declared ui bytes must be accepted");
            let accepted = ok.unwrap();
            prop_assert_eq!(accepted.len() as u64, patch.files[0].bytes);
            let actual_hash = sha256_hex(&accepted);
            prop_assert_eq!(
                actual_hash.as_str(),
                patch.files[0].sha256.as_str()
            );

            // 只在真实长度范围内翻转，避免索引越界掩盖断言本身。
            let index = flip_index % ui_bytes.len();
            let mut tampered = ui_bytes.to_vec();
            tampered[index] ^= flip_mask;
            prop_assert!(
                validated_ui_bytes(&patch, &tampered).is_err(),
                "any byte change must be rejected (index {flip_index})"
            );
        }

        /// 属性 3：文本键中英覆盖，缺一即失败。
        #[test]
        fn prop_text_key_coverage_requires_both_languages(
            drop_zh in any::<bool>(),
            drop_en in any::<bool>(),
            blank in any::<bool>(),
        ) {
            let Ok((patch_bytes, _ui)) = embedded_ui_inputs() else {
                eprintln!("skip prop_text_key_coverage: local assets not prepared");
                return Ok(());
            };
            let mut patch = parse_ui_patch(patch_bytes).unwrap();
            if drop_zh { patch.texts.remove("zh_cn"); }
            if drop_en { patch.texts.remove("en_gb"); }
            if blank && !drop_zh && !drop_en {
                patch.texts.get_mut("zh_cn").unwrap().insert(TEXT_KEY.to_string(), " ".to_string());
            }
            let result = locale_texts(&patch);
            let should_fail = drop_zh || drop_en || blank;
            if should_fail {
                prop_assert!(result.is_err(), "incomplete text must fail closed");
            } else {
                let (zh, en) = result.unwrap();
                prop_assert!(!zh.trim().is_empty());
                prop_assert!(!en.trim().is_empty());
                let zh_file = build_locale_sii(&zh);
                let en_file = build_locale_sii(&en);
                prop_assert_eq!(key_count(&zh_file), 1);
                prop_assert_eq!(key_count(&en_file), 1);
            }
        }
    }
}
