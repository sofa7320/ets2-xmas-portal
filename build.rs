//! 构建期可选嵌入：把**本地自备**的辅助资产编进二进制。
//!
//! 本 crate 不在仓库里携带任何 SCS 游戏资源或第三方 mod 数据。三份辅助资产都由
//! 使用者在本机自行取得（见 `docs/ASSETS.md`），放在 `<crate>/assets/` 或
//! `ETS2_ASSET_DIR` 指向的目录：
//!
//! * `ui/portal_teleport.sii` —— 1.57 `dlc_christmas.scs` 内的 UI 布局原文；
//! * `ui-patch.json` —— 该 UI 的声明（字节数 + SHA-256 + 双语文本）；
//! * `portal-map.json` —— 从地图 mod 解出的门配对。
//!
//! 文件存在就 `include_bytes!` 嵌入，不存在就生成 `None`。因此：
//!
//! * 干净 clone（无 assets）→ 直接可编译、可测试，相关用例明确 skip；
//! * 本机备好 assets → 等价于原有行为（内置回退与生成器都可用）。
//!
//! 资产路径只经由 `include_bytes!` 进入二进制，不会被写进源码树。

use std::path::{Path, PathBuf};

/// 一份可选嵌入资产。
struct Asset {
    /// 相对 `asset_dir` 的路径。
    rel: &'static str,
    /// 生成到代码里的常量名。
    symbol: &'static str,
}

const ASSETS: [Asset; 3] = [
    Asset {
        rel: "ui/portal_teleport.sii",
        symbol: "PORTAL_TELEPORT_SII",
    },
    Asset {
        rel: "ui-patch.json",
        symbol: "UI_PATCH_JSON",
    },
    Asset {
        rel: "portal-map.json",
        symbol: "PORTAL_MAP_JSON",
    },
];

fn main() {
    let manifest_dir = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is always set by cargo"),
    );
    let asset_dir = std::env::var_os("ETS2_ASSET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("assets"));

    println!("cargo:rerun-if-env-changed=ETS2_ASSET_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    // 目录不存在时也要能在它出现后重新构建。
    println!("cargo:rerun-if-changed={}", asset_dir.display());

    let mut generated = String::from(
        "// 本文件由 build.rs 生成，请勿手改。\n\
         // 每份资产：存在则 Some(include_bytes!(..))，否则 None。\n\n",
    );
    let mut present = Vec::new();

    for asset in &ASSETS {
        let path = asset_dir.join(asset.rel);
        println!("cargo:rerun-if-changed={}", path.display());
        match std::fs::read(&path) {
            Ok(bytes) if !bytes.is_empty() => {
                present.push(asset.rel);
                generated.push_str(&format!(
                    "pub const {}: Option<&[u8]> = Some(include_bytes!({:?}));\n",
                    asset.symbol,
                    literal_path(&path),
                ));
            }
            // 缺文件或空文件都视为「未提供资产」，不中断构建。
            _ => {
                generated.push_str(&format!(
                    "pub const {}: Option<&[u8]> = None;\n",
                    asset.symbol
                ));
            }
        }
    }

    if present.is_empty() {
        println!(
            "cargo:warning=未发现本地资产目录 {}（可选）。插件可正常构建；见 docs/ASSETS.md 自行准备。",
            asset_dir.display()
        );
    } else {
        println!(
            "cargo:warning=已嵌入本地资产 {} 份，来自 {}",
            present.len(),
            asset_dir.display()
        );
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR is always set by cargo"));
    let dest = out_dir.join("embedded_assets.rs");
    std::fs::write(&dest, generated)
        .unwrap_or_else(|e| panic!("写入 {} 失败：{e}", dest.display()));
}

/// 把路径转成 `include_bytes!` 能接受的字符串字面量内容。
///
/// Windows 的 `\` 在字符串字面量里是转义符，统一换成 `/`；Rust 在 Windows 上接受
/// 正斜杠路径。含 `"` 的路径无法安全内联，直接报错而不是生成坏代码。
fn literal_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    assert!(
        !text.contains('"'),
        "资产路径含双引号，无法安全内联：{text}"
    );
    text
}