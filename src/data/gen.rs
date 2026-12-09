//! 插件自带数据的离线生成器（传送相关）。
//!
//! 输入：mod zip 路径（以及可选的 1.57 `portal_teleport.sii` 字节，作为内置界面回退）。
//! 输出：`portal-map.json`、`ui-patch.json`（schema 1）。
//!
//! **货物索引（`cargo-index.json`）的生成已随能力分离到独立 crate `ets2_xmas_cargo`。**
//!
//! 生成保证确定性：配对按 `(source, destination)` 排序、文件按 `path` 排序、文本用
//! 有序 map，因此对同一份输入连跑两次字节一致。

use std::collections::BTreeMap;
use std::path::Path;

use crate::archive::ZipArchive;
use crate::data_model::{PortalMap, PortalMapPair, UiPatch, UiPatchFile, SCHEMA_VERSION};
use crate::hash_sha256::sha256_hex;
use crate::portal::parse::PortalRegistry;
use crate::sii;

/// 两份自带数据。
#[derive(Debug, Clone)]
pub struct DataBundle {
    pub portal_map: PortalMap,
    pub ui_patch: UiPatch,
}

/// 传送界面文件路径（内置回退对象）。
pub const UI_TELEPORT_PATH: &str = "ui/online/portal_teleport.sii";

/// 内置本地化文本（不联网，zh_cn 与 en_gb 各一份）。
fn default_texts() -> BTreeMap<String, BTreeMap<String, String>> {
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

/// 从 mod zip 生成两份数据。`ui_teleport_bytes` 是内置的界面文件字节（来自 1.57
/// 原版 `portal_teleport.sii`），为 `None` 时 `ui-patch.json` 不含文件条目。
pub fn generate(zip_path: &Path, ui_teleport_bytes: Option<&[u8]>) -> Result<DataBundle, String> {
    let source = zip_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mod.zip".to_string());
    let mut zip = ZipArchive::open(zip_path).map_err(|e| format!("打开 mod zip 失败：{e}"))?;

    // ---- portal-map ----
    let portals_text = zip
        .read_text("def/europe.wotr_portals.sii")
        .ok_or_else(|| "mod 缺 def/europe.wotr_portals.sii".to_string())?;
    let company_text = zip
        .read_text("def/europe.wotr_company_portals.sii")
        .ok_or_else(|| "mod 缺 def/europe.wotr_company_portals.sii".to_string())?;
    // 解析门位置（同时验证可读；位置数据不进 JSON，落点以 company 配对为准）。
    let _defs = crate::portal::parse::PortalDefRegistry::from_blocks(&sii::parse_sii(&portals_text));
    let registry = PortalRegistry::from_blocks(&sii::parse_sii(&company_text));
    let mut pairs: Vec<PortalMapPair> = registry
        .pairs()
        .iter()
        .map(|pair| PortalMapPair {
            source_uid: pair.source_uid.to_string(),
            destination_uid: pair.destination_uid.to_string(),
            destination_path_first_node_uid: pair
                .destination_path_first_node_uid
                .map(|v| v.to_string()),
            forward: pair.forward,
            city: pair.city.clone(),
            company: pair.company.clone(),
        })
        .collect();
    pairs.sort_by(|a, b| {
        a.source_uid
            .cmp(&b.source_uid)
            .then(a.destination_uid.cmp(&b.destination_uid))
    });
    let portal_map = PortalMap {
        schema: SCHEMA_VERSION,
        source: source.clone(),
        generated_from: vec![
            "def/europe.wotr_portals.sii".to_string(),
            "def/europe.wotr_company_portals.sii".to_string(),
        ],
        pairs,
    };

    // ---- ui-patch ----
    let mut files = Vec::new();
    if let Some(bytes) = ui_teleport_bytes {
        files.push(UiPatchFile {
            path: UI_TELEPORT_PATH.to_string(),
            bytes: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        });
    }
    let ui_patch = UiPatch {
        schema: SCHEMA_VERSION,
        files,
        texts: default_texts(),
    };

    Ok(DataBundle {
        portal_map,
        ui_patch,
    })
}

impl DataBundle {
    /// 两份数据的规范化字节，按固定顺序返回 `(文件名, 字节)`。
    pub fn canonical_files(&self) -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("portal-map.json", self.portal_map.to_canonical_bytes()),
            ("ui-patch.json", self.ui_patch.to_canonical_bytes()),
        ]
    }

    /// 把两份数据写到目录（先写临时文件再改名替换），保证原子与幂等。
    pub fn write_to_dir(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        for (name, bytes) in self.canonical_files() {
            let final_path = dir.join(name);
            let tmp_path = dir.join(format!(".{name}.tmp"));
            std::fs::write(&tmp_path, &bytes)?;
            std::fs::rename(&tmp_path, &final_path)?;
        }
        Ok(())
    }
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

    /// 1.57 `portal_teleport.sii` 字节：优先环境变量 `ETS2_TEST_UI_TELEPORT_SII`，
    /// 其次本地资产目录里嵌入的那份；都没有返回 `None`（调用方跳过用例）。
    fn ui_bytes() -> Option<Vec<u8>> {
        std::env::var_os("ETS2_TEST_UI_TELEPORT_SII")
            .map(PathBuf::from)
            .and_then(|path| std::fs::read(path).ok())
            .or_else(|| crate::assets::portal_teleport_sii().map(<[u8]>::to_vec))
    }

    #[test]
    fn generation_is_deterministic_across_disk_runs() {
        let Some(zip) = mod_zip() else {
            eprintln!("skip: mod zip not present");
            return;
        };
        let ui = match ui_bytes() {
            Some(bytes) => bytes,
            None => {
                eprintln!("skip: portal_teleport.sii not available (set ETS2_TEST_UI_TELEPORT_SII or build.rs assets)");
                return;
            }
        };
        let first = generate(&zip, Some(&ui)).expect("generate #1");
        let second = generate(&zip, Some(&ui)).expect("generate #2");
        // 字节一致（连跑两次哈希相同）。
        assert_eq!(first.portal_map.to_canonical_bytes(), second.portal_map.to_canonical_bytes());
        assert_eq!(first.ui_patch.to_canonical_bytes(), second.ui_patch.to_canonical_bytes());

        // 磁盘两次写入后哈希相同。
        let dir1 = std::env::temp_dir().join(format!("ets2xp_gen1_{}", std::process::id()));
        let dir2 = std::env::temp_dir().join(format!("ets2xp_gen2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir1);
        let _ = std::fs::remove_dir_all(&dir2);
        first.write_to_dir(&dir1).expect("write #1");
        second.write_to_dir(&dir2).expect("write #2");
        for name in ["portal-map.json", "ui-patch.json"] {
            let a = std::fs::read(dir1.join(name)).expect("read a");
            let b = std::fs::read(dir2.join(name)).expect("read b");
            assert_eq!(a, b, "{name} bytes differ across runs");
            assert_eq!(sha256_hex(&a), sha256_hex(&b), "{name} hash differs");
        }
        let _ = std::fs::remove_dir_all(&dir1);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn generated_bundle_has_real_content() {
        let Some(zip) = mod_zip() else {
            eprintln!("skip: mod zip not present");
            return;
        };
        let ui = match ui_bytes() {
            Some(bytes) => bytes,
            None => {
                eprintln!("skip: portal_teleport.sii not available (set ETS2_TEST_UI_TELEPORT_SII or build.rs assets)");
                return;
            }
        };
        let bundle = generate(&zip, Some(&ui)).expect("generate");
        assert!(!bundle.portal_map.pairs.is_empty(), "pairs non-empty");
        assert_eq!(bundle.ui_patch.files.len(), 1);
        assert_eq!(bundle.ui_patch.files[0].sha256.len(), 64);
        assert_eq!(bundle.ui_patch.schema, 1);
    }

    #[test]
    fn write_to_dir_is_idempotent_no_leftover_tmp() {
        let Some(zip) = mod_zip() else {
            eprintln!("skip: mod zip not present");
            return;
        };
        let ui = match ui_bytes() {
            Some(bytes) => bytes,
            None => {
                eprintln!("skip: portal_teleport.sii not available (set ETS2_TEST_UI_TELEPORT_SII or build.rs assets)");
                return;
            }
        };
        let bundle = generate(&zip, Some(&ui)).expect("generate");
        let dir = std::env::temp_dir().join(format!("ets2xp_genidem_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        bundle.write_to_dir(&dir).expect("write #1");
        bundle.write_to_dir(&dir).expect("write #2");
        // 二次运行后不应残留 .tmp 文件。
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 用内建的最小 zip 写出器造一个最小 mod，验证不依赖真实大 zip 也能生成。
    fn build_store_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let offset = out.len() as u32;
            let name_bytes = name.as_bytes();
            // local file header
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes()); // version
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method=store
            out.extend_from_slice(&0u16.to_le_bytes()); // modtime
            out.extend_from_slice(&0u16.to_le_bytes()); // moddate
            out.extend_from_slice(&0u32.to_le_bytes()); // crc (未校验)
            out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // comp size
            out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // uncomp size
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);
            // central directory record
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes()); // version made by
            central.extend_from_slice(&20u16.to_le_bytes()); // version needed
            central.extend_from_slice(&0u16.to_le_bytes()); // flags
            central.extend_from_slice(&0u16.to_le_bytes()); // method
            central.extend_from_slice(&0u16.to_le_bytes()); // modtime
            central.extend_from_slice(&0u16.to_le_bytes()); // moddate
            central.extend_from_slice(&0u32.to_le_bytes()); // crc
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes()); // extra
            central.extend_from_slice(&0u16.to_le_bytes()); // comment
            central.extend_from_slice(&0u16.to_le_bytes()); // disk
            central.extend_from_slice(&0u16.to_le_bytes()); // int attrs
            central.extend_from_slice(&0u32.to_le_bytes()); // ext attrs
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        // EOCD
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn generates_from_synthetic_zip() {
        let dir = std::env::temp_dir().join(format!("ets2xp_synth_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("synthetic_mod.zip");
        let zip_bytes = build_store_zip(&[
            (
                "def/europe.wotr_portals.sii",
                b"SiiNunit\n{\nportal_def : a { \n item_uid: 1\n placement: (&3f800000, 0, 0) (0; 0, 0, 0)\n}\n}\n",
            ),
            (
                "def/europe.wotr_company_portals.sii",
                b"SiiNunit\n{\ncompany_portals_def : p {\n company: ai\n city: nis\n source_portal_uid: 100\n destination_portal_uid: 200\n destination_path_first_node_uid: 300\n destination_path_first_node_forward: true\n}\n}\n",
            ),
        ]);
        std::fs::write(&zip_path, &zip_bytes).unwrap();
        let bundle = generate(&zip_path, Some(b"ui-bytes")).expect("generate synthetic");
        assert_eq!(bundle.portal_map.pairs.len(), 1);
        assert_eq!(bundle.portal_map.pairs[0].source_uid, "100");
        assert_eq!(bundle.ui_patch.files[0].bytes, 8);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
