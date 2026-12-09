//! 运行时定位插件自带数据目录。
//!
//! 装机后数据文件与 DLL 一起放在 `bin\win_x64\plugins\ets2_xmas_portal\data\`。
//! 路径必须**运行时**从「本 DLL 所在目录」推出：
//!
//! * 不依赖 `CARGO_MANIFEST_DIR`（那是构建机源码路径，装机后不存在）；
//! * 不依赖当前工作目录（游戏启动时的工作目录不可控）。
//!
//! 目录不存在时返回 `None`，由调用方把能力降级为 `DataDirMissing`，不 panic。

use std::path::{Path, PathBuf};

/// 插件在 `plugins\` 目录下使用的子目录名（与日志、数据共用）。
pub const PLUGIN_SUBDIR: &str = crate::PLUGIN_NAME;

/// 数据目录子路径 `ets2_xmas_portal\data`。
pub const DATA_SUBDIR: &str = "data";

/// 在给定「DLL 所在目录」下拼出数据目录：`<module_dir>\ets2_xmas_portal\data`。
///
/// 纯函数，便于单测注入任意目录（真机目录、临时目录）。
pub fn data_dir_below(module_dir: &Path) -> PathBuf {
    module_dir.join(PLUGIN_SUBDIR).join(DATA_SUBDIR)
}

/// 生产入口：从本 DLL 所在目录推出数据目录，目录不存在返回 `None`。
pub fn plugin_data_dir() -> Option<PathBuf> {
    let module_dir = crate::current_module_dir()?;
    let dir = data_dir_below(&module_dir);
    if dir.is_dir() {
        Some(dir)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_below_appends_plugin_and_data_segments() {
        let module_dir = Path::new(r"X:\games\ETS2\bin\win_x64\plugins");
        assert_eq!(
            data_dir_below(module_dir),
            PathBuf::from(r"X:\games\ETS2\bin\win_x64\plugins\ets2_xmas_portal\data")
        );
    }

    #[test]
    fn data_dir_below_has_no_source_path_fragment() {
        // 用一个临时目录冒充「已安装的 DLL 目录」：结果只应是该目录下拼出的相对
        // 子路径，绝不包含构建机源码路径片段（CARGO_MANIFEST_DIR）。
        let fake_module_dir = std::env::temp_dir().join("ets2xp_fake_plugins");
        let dir = data_dir_below(&fake_module_dir);
        let text = dir.display().to_string();
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        assert!(
            !text.contains(manifest_dir),
            "data dir must not embed the build-machine source path: {text}"
        );
        assert!(
            dir.ends_with(Path::new(PLUGIN_SUBDIR).join(DATA_SUBDIR)),
            "data dir must end with <plugin>\\data: {text}"
        );
        // 也不应包含源目录里独有的 `src` 段（装机路径里不会有 src）。
        assert!(!dir.components().any(|c| c.as_os_str() == "src"), "{text}");
    }

    #[test]
    fn plugin_data_dir_is_none_or_a_plugin_data_dir() {
        // 真机路径：测试进程的 DLL 在 target\... 下，通常没有 data 目录 → None；
        // 若恰好存在，也必须以 <plugin>\data 结尾且不等于编译期源码数据目录。
        if let Some(dir) = plugin_data_dir() {
            assert!(dir.ends_with(Path::new(PLUGIN_SUBDIR).join(DATA_SUBDIR)), "{dir:?}");
            let compile_time = Path::new(env!("CARGO_MANIFEST_DIR")).join(DATA_SUBDIR);
            assert_ne!(dir, compile_time, "must not resolve to the compile-time source dir");
        }
    }
}
