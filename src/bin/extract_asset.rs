//! `extract_asset`：从**你本机合法持有**的游戏/mod 文件里提取辅助资产。
//!
//! 本仓库不携带任何 SCS 游戏资源或第三方 mod 数据。这个程序做的是「把你自己机器
//! 上已经有的字节读出来、算好哈希、落到 `assets/`」，因此它本身不含也不下载任何
//! 第三方内容。
//!
//! # 用法
//!
//! ```text
//! # 1) 从 SCS 归档里取出 1.57 原版传送界面，并生成配套的 ui-patch.json
//! cargo run --release --bin extract_asset -- ui <dlc_christmas.scs> <assets_dir>
//!
//! # 2) 从圣诞地图 mod 生成 portal-map.json
//! cargo run --release --bin extract_asset -- portals <mod.zip> <assets_dir>
//!
//! # 3) 列出归档里所有匹配某个子串的路径（不确定文件名时用）
//! cargo run --release --bin extract_asset -- list <archive> <substring>
//! ```
//!
//! 输出目录就是 `build.rs` 默认读取的 `assets/`（见 `docs/ASSETS.md`）。

use std::path::PathBuf;

use ets2_xmas_portal::archive::hashfs::Archive;
use ets2_xmas_portal::archive::zipfs::ZipArchive;
use ets2_xmas_portal::data::generate;
use ets2_xmas_portal::hash_sha256::sha256_hex;
use ets2_xmas_portal::portal::ui::UI_PATH;

const USAGE: &str = "\
usage:
  extract_asset ui      <dlc_christmas.scs> <assets_dir>
  extract_asset portals <mod.zip>           <assets_dir>
  extract_asset list    <archive>           <substring>
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    let code = match args[0].as_str() {
        "ui" if args.len() >= 3 => extract_ui(PathBuf::from(&args[1]), PathBuf::from(&args[2])),
        "portals" if args.len() >= 3 => {
            extract_portals(PathBuf::from(&args[1]), PathBuf::from(&args[2]))
        }
        "list" if args.len() >= 3 => list(&args[1], &args[2]),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code);
}

/// 从 SCS 归档取出 `ui/online/portal_teleport.sii`，并写出配套 `ui-patch.json`。
fn extract_ui(scs: PathBuf, assets_dir: PathBuf) -> i32 {
    if !scs.exists() {
        eprintln!("归档不存在：{}", scs.display());
        return 1;
    }
    let mut archive = match Archive::open(&scs) {
        Ok(archive) => archive,
        Err(error) => {
            eprintln!("打开归档失败（需要 HashFS v2 的 .scs）：{error}");
            return 1;
        }
    };
    let bytes = match archive.try_read(UI_PATH) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("归档里没有 {UI_PATH}：{error}");
            eprintln!("提示：先用 `extract_asset list <archive> portal_teleport` 确认路径。");
            return 1;
        }
    };

    let ui_dir = assets_dir.join("ui");
    if let Err(error) = std::fs::create_dir_all(&ui_dir) {
        eprintln!("创建目录失败 {}：{error}", ui_dir.display());
        return 1;
    }
    let ui_path = ui_dir.join("portal_teleport.sii");
    if let Err(error) = std::fs::write(&ui_path, &bytes) {
        eprintln!("写入失败 {}：{error}", ui_path.display());
        return 1;
    }

    // 用同一份字节生成 ui-patch.json，保证声明与实际一致（含双语提示文本）。
    let patch_bytes = match build_ui_patch(&bytes) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("生成 ui-patch.json 失败：{error}");
            return 1;
        }
    };
    let patch_path = assets_dir.join("ui-patch.json");
    if let Err(error) = std::fs::write(&patch_path, &patch_bytes) {
        eprintln!("写入失败 {}：{error}", patch_path.display());
        return 1;
    }

    println!("wrote {}", ui_path.display());
    println!("  bytes  = {}", bytes.len());
    println!("  sha256 = {}", sha256_hex(&bytes));
    println!("wrote {}", patch_path.display());
    0
}

/// 生成 `ui-patch.json` 的字节：只保留界面声明与文本部分。
fn build_ui_patch(ui_bytes: &[u8]) -> Result<Vec<u8>, String> {
    use ets2_xmas_portal::data_model::{UiPatch, UiPatchFile, SCHEMA_VERSION};

    // 与 lib.rs 使用同一套内置文本，避免两处漂移。
    let mut texts = std::collections::BTreeMap::new();
    let mut zh = std::collections::BTreeMap::new();
    zh.insert("portal_pml".to_string(), "按 E 通过传送门".to_string());
    texts.insert("zh_cn".to_string(), zh);
    let mut en = std::collections::BTreeMap::new();
    en.insert(
        "portal_pml".to_string(),
        "Press E to travel through the portal".to_string(),
    );
    texts.insert("en_gb".to_string(), en);

    let patch = UiPatch {
        schema: SCHEMA_VERSION,
        files: vec![UiPatchFile {
            path: UI_PATH.to_string(),
            bytes: ui_bytes.len() as u64,
            sha256: sha256_hex(ui_bytes),
        }],
        texts,
    };
    Ok(patch.to_canonical_bytes())
}

/// 从地图 mod 的 zip 生成 `portal-map.json`。
fn extract_portals(mod_zip: PathBuf, assets_dir: PathBuf) -> i32 {
    if !mod_zip.exists() {
        eprintln!("mod zip 不存在：{}", mod_zip.display());
        return 1;
    }
    if let Err(error) = std::fs::create_dir_all(&assets_dir) {
        eprintln!("创建目录失败 {}：{error}", assets_dir.display());
        return 1;
    }
    // 界面字节可能还没准备；generate 允许 None（此时 ui-patch 不含文件条目）。
    let ui = std::fs::read(assets_dir.join("ui").join("portal_teleport.sii")).ok();
    let bundle = match generate(&mod_zip, ui.as_deref()) {
        Ok(bundle) => bundle,
        Err(error) => {
            eprintln!("生成失败：{error}");
            eprintln!("提示：mod zip 里需要 def/europe.wotr_portals.sii 与 def/europe.wotr_company_portals.sii");
            return 1;
        }
    };

    let portal_map = assets_dir.join("portal-map.json");
    let bytes = bundle.portal_map.to_canonical_bytes();
    if let Err(error) = std::fs::write(&portal_map, &bytes) {
        eprintln!("写入失败 {}：{error}", portal_map.display());
        return 1;
    }
    println!("wrote {}", portal_map.display());
    println!("  pairs = {}", bundle.portal_map.pairs.len());

    // 若界面字节已就位，顺手把 ui-patch.json 也对齐（避免两份哈希不同步）。
    if let Some(ui_bytes) = ui {
        if let Ok(patch) = build_ui_patch(&ui_bytes) {
            let path = assets_dir.join("ui-patch.json");
            if std::fs::write(&path, &patch).is_ok() {
                println!("rewrote {} to match the local ui bytes", path.display());
            }
        }
    }
    0
}

/// 列出归档中所有包含 `substring` 的路径（大小写不敏感）。
///
/// HashFS 没有「遍历全部条目」的接口，只能从根目录逐层 `list` 下去；深度与条目数
/// 都有上限，遇到读不动的目录就跳过并计数，最后如实报告已走到的范围。
fn list(archive_path: &str, substring: &str) -> i32 {
    let path = PathBuf::from(archive_path);
    if !path.exists() {
        eprintln!("文件不存在：{}", path.display());
        return 1;
    }
    let needle = substring.to_ascii_lowercase();

    if let Ok(mut archive) = Archive::open(&path) {
        let mut hits = Vec::new();
        let mut unreadable = 0usize;
        walk_hashfs(&mut archive, "", &needle, &mut hits, &mut unreadable, 0);
        hits.sort();
        for name in &hits {
            println!("{name}");
        }
        println!(
            "{} match(es) in HashFS archive ({} 个目录无法列出)",
            hits.len(),
            unreadable
        );
        return 0;
    }

    match ZipArchive::open(&path) {
        Ok(archive) => {
            let mut hits: Vec<String> = archive
                .entry_names()
                .into_iter()
                .filter(|name| name.to_ascii_lowercase().contains(&needle))
                .collect();
            hits.sort();
            for name in &hits {
                println!("{name}");
            }
            println!("{} match(es) in zip archive", hits.len());
            0
        }
        Err(error) => {
            eprintln!("既不是 HashFS 也不是 zip：{error}");
            1
        }
    }
}

/// HashFS 目录递归上限：防止损坏归档里的自引用把遍历拖死。
const MAX_LIST_DEPTH: usize = 24;
/// 已列出的路径上限。
const MAX_LIST_ENTRIES: usize = 200_000;

/// 从 `dir`（相对路径，根为 `""`）向下收集匹配路径。
fn walk_hashfs(
    archive: &mut Archive,
    dir: &str,
    needle: &str,
    hits: &mut Vec<String>,
    unreadable: &mut usize,
    depth: usize,
) {
    if depth >= MAX_LIST_DEPTH || hits.len() >= MAX_LIST_ENTRIES {
        return;
    }
    // 根目录用空串表示；HashFS 的目录列表本身不含父路径。
    let listing = match archive.list(dir) {
        Some(listing) => listing,
        None => {
            if depth > 0 {
                *unreadable += 1;
            }
            return;
        }
    };

    for file in &listing.files {
        let full = if dir.is_empty() {
            file.clone()
        } else {
            format!("{dir}/{file}")
        };
        if full.to_ascii_lowercase().contains(needle) {
            hits.push(full);
            if hits.len() >= MAX_LIST_ENTRIES {
                return;
            }
        }
    }
    for sub in &listing.subdirectories {
        // 子目录名可能带前导 `/`（见 hashfs.rs 文件头说明）。
        let name = sub.trim_start_matches('/');
        let next = if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        };
        walk_hashfs(archive, &next, needle, hits, unreadable, depth + 1);
    }
}