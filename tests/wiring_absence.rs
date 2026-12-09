//! 探索用例：证明运行时能力从未被接线。
//!
//! 本用例在**未修复**代码上必须失败；它用文本扫描检查：
//!
//! * `init_impl` 体内必须出现 `hook::install` 与 `Scheduler::new` 两类装配调用
//!   （货物能力的 `register_market` / `register_quick_jobs` 已分离到 `ets2_xmas_cargo`）；
//! * `frame_start_callback` 体内必须出现 `pump` 调用。
//!
//! 修复前这两个函数只有占位语句（`let _ = boot_plan;` 与首帧日志），因此用例
//! 失败并列出缺失的调用点，作为「能力模块零调用」的可执行证据。
//!
//! _Requirements: 1.1, 1.5_

use std::fs;
use std::path::{Path, PathBuf};

fn src_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// 去掉文件里的 `#[cfg(test)]` 之后的所有内容（测试块一律不算生产调用）。
fn non_test_part(source: &str) -> &str {
    match source.find("#[cfg(test)]") {
        Some(index) => &source[..index],
        None => source,
    }
}

/// 收集 `src` 下所有 `.rs` 文件（递归）。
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

/// 从 `'` 起判断是否是一个真正的字符字面量 `'x'` / `'\n'`；否则视为生命周期。
fn is_char_literal(bytes: &[u8], at: usize) -> bool {
    if bytes.get(at) != Some(&b'\'') {
        return false;
    }
    match bytes.get(at + 1) {
        Some(b'\\') => {
            // '\x' 或 '\u{...}'：向后找闭合引号，最多 12 字节。
            bytes
                .iter()
                .take((at + 12).min(bytes.len()))
                .skip(at + 2)
                .any(|&byte| byte == b'\'')
        }
        Some(_) => bytes.get(at + 2) == Some(&b'\''),
        None => false,
    }
}

/// 从 `open` 位置的 `{` 找匹配的 `}`，跳过注释与字符串/字符字面量。
fn match_brace(source: &str, open: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut depth = 0i32;
    let mut index = open;
    while index < bytes.len() {
        let byte = bytes[index];
        let next = bytes.get(index + 1).copied();
        // 行注释
        if byte == b'/' && next == Some(b'/') {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        // 块注释
        if byte == b'/' && next == Some(b'*') {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index += 2;
            continue;
        }
        // 字符串字面量
        if byte == b'"' {
            index += 1;
            while index < bytes.len() {
                match bytes[index] {
                    b'\\' => index += 2,
                    b'"' => {
                        index += 1;
                        break;
                    }
                    _ => index += 1,
                }
            }
            continue;
        }
        // 字符字面量
        if byte == b'\'' && is_char_literal(bytes, index) {
            index += 1;
            while index < bytes.len() {
                match bytes[index] {
                    b'\\' => index += 2,
                    b'\'' => {
                        index += 1;
                        break;
                    }
                    _ => index += 1,
                }
            }
            continue;
        }
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// 找出名为 `name` 的函数体（花括号内的文本）。
fn function_body<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("fn {name}");
    let mut search_from = 0;
    while let Some(relative) = source[search_from..].find(&needle) {
        let start = search_from + relative;
        let before_ok = source[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        if before_ok {
            if let Some(brace_relative) = source[start..].find('{') {
                let brace_start = start + brace_relative;
                if let Some(end) = match_brace(source, brace_start) {
                    return Some(&source[brace_start + 1..end]);
                }
            }
        }
        search_from = start + needle.len();
    }
    None
}

/// 在整棵 `src` 树里统计某符号在**非测试**代码中出现的次数。
fn production_occurrences(symbol: &str) -> usize {
    let mut files = Vec::new();
    collect_rs_files(&src_root(), &mut files);
    let mut total = 0;
    for file in files {
        if let Ok(text) = fs::read_to_string(&file) {
            // 生产调用：排除该文件里 `#[cfg(test)]` 之后的部分。
            total += non_test_part(&text).matches(symbol).count();
        }
    }
    total
}

#[test]
fn runtime_capabilities_are_wired_into_the_entrypoints() {
    let lib_path = src_root().join("lib.rs");
    let source = fs::read_to_string(&lib_path).expect("read src/lib.rs");
    let production = non_test_part(&source);

    let init_body = function_body(production, "init_impl").expect("init_impl must exist");
    let frame_body =
        function_body(production, "frame_start_callback").expect("frame_start_callback must exist");

    // init_impl 必须装配传送能力与调度器。
    // （货物能力已分离到 ets2_xmas_cargo，本插件不再装配 register_market / register_quick_jobs。）
    let required_in_init = [
        ("hook::install", "portal 挂钩安装"),
        ("Scheduler::new", "调度器构造"),
    ];
    let mut missing: Vec<String> = Vec::new();
    for (symbol, label) in required_in_init {
        if !init_body.contains(symbol) {
            missing.push(format!(
                "init_impl 缺少 `{symbol}`（{label}）；全 crate 生产调用次数={}",
                production_occurrences(symbol)
            ));
        }
    }

    // frame_start_callback 必须每帧 pump 调度器。
    if !frame_body.contains("pump") {
        missing.push(format!(
            "frame_start_callback 缺少 `pump`（每帧驱动调度器）；全 crate 生产调用次数={}",
            production_occurrences("pump")
        ));
    }

    assert!(
        missing.is_empty(),
        "能力模块从未被接线，缺失的调用点清单：\n- {}",
        missing.join("\n- ")
    );
}
