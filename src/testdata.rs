//! 测试专用数据供给：把本机自备资产以**编译期嵌入**的方式交给单测。
//!
//! 资产由 `build.rs` 决定（见 [`crate::assets`]）：仓库不携带任何 SCS 游戏资源或
//! 第三方 mod 数据，使用者按 `docs/ASSETS.md` 自行准备后才会被嵌入。
//!
//! 因此这里的读取函数返回 `Option`：资产缺失时调用方应当明确 `skip:`，而不是伪造
//! 字节或让测试失败。
//!
//! 本模块只在测试构建里编译（`#[cfg(test)] mod testdata`）。

/// `portal-map.json` 原始字节；未准备资产时为 `None`。
pub fn portal_map_json() -> Option<&'static [u8]> {
    crate::assets::portal_map_json()
}

/// `ui-patch.json` 原始字节；未准备资产时为 `None`。
pub fn ui_patch_json() -> Option<&'static [u8]> {
    crate::assets::ui_patch_json()
}

/// 把两份传送数据 JSON 写进一个新的临时目录，返回该目录路径。
///
/// 供「需要目录入参」的加载测试使用（例如 `contract::load_and_validate(dir, ..)`）。
/// 资产不全时返回 `None`，调用方跳过。调用方负责在用完后 `remove_dir_all`。
pub fn write_portal_bundle_to_temp(tag: &str) -> Option<std::path::PathBuf> {
    let portal_map = portal_map_json()?;
    let ui_patch = ui_patch_json()?;

    let mut dir = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    dir.push(format!("ets2xp_data_{tag}_{}_{}", std::process::id(), nanos));
    std::fs::create_dir_all(&dir).expect("create temp data dir");
    std::fs::write(dir.join("portal-map.json"), portal_map).expect("write portal-map");
    std::fs::write(dir.join("ui-patch.json"), ui_patch).expect("write ui-patch");
    Some(dir)
}