//! `gen_companion`：生成伴随资源包。
//!
//! 用法（Windows PowerShell）：
//!
//! ```text
//! cargo run --bin gen_companion -- <mod.zip> <out_zip> [package_version]
//! ```
//!
//! 默认 `package_version` 为 `1.57`（与 mod 同值）。成功时打印条目清单
//! （路径、字节数、SHA-256）与总字节数。

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: gen_companion <mod.zip> <out_zip> [package_version]");
        std::process::exit(2);
    }
    let mod_zip = PathBuf::from(&args[0]);
    let out = PathBuf::from(&args[1]);
    let version = args.get(2).map(|s| s.as_str()).unwrap_or("1.57");

    match ets2_xmas_portal::data::gen_companion::generate_companion(&mod_zip, version, &out) {
        Ok(report) => {
            for (path, bytes, sha256) in &report.entries {
                println!("{path}\t{bytes}\t{sha256}");
            }
            println!(
                "wrote {} ({} entries, {} bytes)",
                out.display(),
                report.entries.len(),
                report.total_bytes
            );
        }
        Err(error) => {
            eprintln!("generate_companion failed: {error}");
            std::process::exit(1);
        }
    }
}