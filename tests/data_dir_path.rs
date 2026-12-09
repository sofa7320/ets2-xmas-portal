//! 探索用例：证明数据目录来自编译期宏 `CARGO_MANIFEST_DIR`。
//!
//! `env!("CARGO_MANIFEST_DIR")` 在**编译期**展开为构建机的源码路径并写进二进制，
//! 装机后插件在玩家机器上读不到那三份 JSON。本用例断言源码树里不再有任何一处
//! 「用 `CARGO_MANIFEST_DIR` 拼 `data` 目录」的写法。
//!
//! 修复前命中 5 处（测试辅助函数），用例失败并逐条列出文件与行号；任务 2.2 把
//! 这些辅助函数改成运行时解析后，本用例转为通过。
//!
//! `sched.rs` 与 `resource_check.rs` 里对 `CARGO_MANIFEST_DIR` 的其他用途
//! （拼 `.kaze` 上下文、拼伴随包路径）不是数据目录，不计入违规。
//!
//! _Requirements: 1.2_

use std::fs;
use std::path::{Path, PathBuf};

fn src_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// 该行是否「用 CARGO_MANIFEST_DIR 拼 data 目录」。
fn is_data_dir_from_manifest(line: &str) -> bool {
    line.contains("CARGO_MANIFEST_DIR") && line.contains("\"data\"")
}

/// 若某个函数定义在 `#[cfg(test)]` 之后，则它属于测试模块（仅用于报告分类）。
fn line_is_in_test_module(source: &str, line_index: usize) -> bool {
    let mut in_test = false;
    for (index, line) in source.lines().enumerate() {
        if index > line_index {
            break;
        }
        if line.contains("#[cfg(test)]") {
            in_test = true;
        }
    }
    in_test
}

#[test]
fn data_directory_is_not_built_from_cargo_manifest_dir() {
    let mut files = Vec::new();
    collect_rs_files(&src_root(), &mut files);
    files.sort();

    let mut violations: Vec<String> = Vec::new();
    let mut production_violations: Vec<String> = Vec::new();

    for file in &files {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        let relative = file
            .strip_prefix(src_root())
            .unwrap_or(file)
            .display()
            .to_string();
        for (index, line) in text.lines().enumerate() {
            if is_data_dir_from_manifest(line) {
                let in_test = line_is_in_test_module(&text, index);
                let tag = if in_test { "测试模块" } else { "生产代码" };
                let entry = format!("{relative}:{} [{tag}] {}", index + 1, line.trim());
                violations.push(entry.clone());
                if !in_test {
                    production_violations.push(entry);
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "数据目录仍在用 CARGO_MANIFEST_DIR 拼接（编译期路径，装机后不可用），共 {} 处：\n{}",
        violations.len(),
        violations.join("\n")
    );
    // 生产代码永不允许出现这种写法（测试模块修好后这条也保持为 0）。
    assert!(
        production_violations.is_empty(),
        "生产代码里出现 CARGO_MANIFEST_DIR 拼 data 目录：\n{}",
        production_violations.join("\n")
    );
}
