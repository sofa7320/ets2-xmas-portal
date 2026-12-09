//! `gen_data`：离线生成插件自带数据。
//!
//! 用法（Windows PowerShell）：
//!
//! ```text
//! cargo run --bin gen_data -- <mod.zip> <out_dir> [--ui <portal_teleport.sii>]
//! ```
//!
//! 产出 `<out_dir>/portal-map.json` 与
//! `<out_dir>/ui-patch.json`（schema 1）。先写临时文件再替换；同一输入连跑两次
//! 字节一致。

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: gen_data <mod.zip> <out_dir> [--ui <portal_teleport.sii>]");
        std::process::exit(2);
    }
    let zip_path = PathBuf::from(&args[0]);
    let out_dir = PathBuf::from(&args[1]);
    let ui_bytes = args
        .iter()
        .position(|a| a == "--ui")
        .and_then(|i| args.get(i + 1))
        .and_then(|path| std::fs::read(path).ok());

    let bundle = match ets2_xmas_portal::data::generate(&zip_path, ui_bytes.as_deref()) {
        Ok(bundle) => bundle,
        Err(error) => {
            eprintln!("generate failed: {error}");
            std::process::exit(1);
        }
    };

    if let Err(error) = bundle.write_to_dir(&out_dir) {
        eprintln!("write failed: {error}");
        std::process::exit(1);
    }

    for (name, bytes) in bundle.canonical_files() {
        println!(
            "{name}: {} bytes sha256={}",
            bytes.len(),
            ets2_xmas_portal::hash_sha256::sha256_hex(&bytes)
        );
    }
    println!("pairs={}", bundle.portal_map.pairs.len());
}
