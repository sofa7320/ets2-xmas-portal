//! 测试专用数据供给：把 crate 源码里的 `data/` 内容以**编译期嵌入**的方式交给单测。
//!
//! 为什么不用 `env!("CARGO_MANIFEST_DIR")` 拼 `data` 目录：那会把「编译期路径」
//! 带进测试逻辑。测试只需要具体文件的字节，所以直接 `include_bytes!` 嵌入文件本身。
//!
//! 本模块只在测试构建里编译（`#[cfg(test)] mod testdata`）。
//!
//! 注：`cargo-index.json` 已随货物能力分离到 `ets2_xmas_cargo`，本插件的测试数据
//! 只剩传送相关的两份。

/// `portal-map.json` 原始字节。
pub const PORTAL_MAP_JSON: &[u8] = include_bytes!("../data/portal-map.json");
/// `ui-patch.json` 原始字节。
pub const UI_PATCH_JSON: &[u8] = include_bytes!("../data/ui-patch.json");

/// 把两份传送数据 JSON 写进一个新的临时目录，返回该目录路径。
///
/// 供「需要目录入参」的加载测试使用（例如 `contract::load_and_validate(dir, ..)`）。
/// 调用方负责在用完后 `remove_dir_all`。
pub fn write_portal_bundle_to_temp(tag: &str) -> std::path::PathBuf {
    let mut dir = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    dir.push(format!("ets2xp_data_{tag}_{}_{}", std::process::id(), nanos));
    std::fs::create_dir_all(&dir).expect("create temp data dir");
    std::fs::write(dir.join("portal-map.json"), PORTAL_MAP_JSON).expect("write portal-map");
    std::fs::write(dir.join("ui-patch.json"), UI_PATCH_JSON).expect("write ui-patch");
    dir
}
