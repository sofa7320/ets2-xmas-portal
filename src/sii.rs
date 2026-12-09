//! SII 文本解析（SCS 的 `.sii` / `.sui` 文本格式）的通用块解析器。
//!
//! SII 结构有两种头写法，两种都要认：
//!
//! ```text
//! portal_def : _nameless.16a.ddb0 {      // 头和 `{` 同一行
//!  item_uid: 11599701694518788
//! }
//!
//! cargo_data: cargo.x_amail              // 头单独一行，`{` 在下一行
//! {
//!  name: "Christmas Assorted Mail"
//! }
//! ```
//!
//! 解析成一个扁平块列表，每个块记录类型、名字和有序的 `(键, 值)` 字段。多值字段
//! `body_types[]: ...` 的键名去掉了 `[]` 后缀，值按出现顺序保留。

/// 一个解析出的 SII 块。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: String,
    pub name: String,
    pub fields: Vec<(String, String)>,
}

impl Block {
    /// 取第一个匹配键的值。
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// 取所有匹配键的值（多值字段）。
    pub fn get_all(&self, key: &str) -> Vec<&str> {
        self.fields
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }
}

/// 解析一段 SII 文本为块列表。容忍空行、`SiiNunit` 外层包裹与多字节 UTF-8。
pub fn parse_sii(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut current: Option<Block> = None;
    let mut pending: Option<(String, String)> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        match current.as_mut() {
            // 正在收集一个块。
            Some(block) => {
                if line == "}" {
                    blocks.push(current.take().unwrap());
                } else if let Some((key, value)) = split_field(line) {
                    block.fields.push((key, value));
                }
                // 其它情况（多余的 `{` 等）忽略。
            }
            // 不在块内：识别块头。
            None => {
                if line == "SiiNunit" || line == "}" {
                    continue;
                }
                if line == "{" || line.ends_with('{') {
                    // 头与 `{` 同一行，或头在上一行、`{` 单独一行。
                    let header_text = line.trim_end_matches('{').trim();
                    if !header_text.is_empty() {
                        if let Some((kind, name)) = split_header(header_text) {
                            current = Some(Block {
                                kind,
                                name,
                                fields: Vec::new(),
                            });
                        }
                    } else if let Some((kind, name)) = pending.take() {
                        current = Some(Block {
                            kind,
                            name,
                            fields: Vec::new(),
                        });
                    }
                } else if line.contains(':') {
                    // 头单独一行，`{` 在下一行。
                    pending = split_header(line);
                }
            }
        }
    }
    blocks
}

/// 拆块头 `kind : name`（可能带尾部 `{` 的残余空白）。
fn split_header(text: &str) -> Option<(String, String)> {
    let text = text.trim().trim_end_matches('{').trim();
    let colon = text.find(':')?;
    let kind = text[..colon].trim();
    let name = text[colon + 1..].trim();
    if kind.is_empty() {
        return None;
    }
    Some((kind.to_string(), name.to_string()))
}

/// 拆字段 `key: value` 或 `key[]: value`（去掉 `[]` 后缀）。
fn split_field(line: &str) -> Option<(String, String)> {
    let colon = line.find(':')?;
    let mut key = line[..colon].trim();
    if let Some(stripped) = key.strip_suffix("[]") {
        key = stripped.trim();
    }
    let value = line[colon + 1..].trim();
    if key.is_empty() {
        return None;
    }
    Some((key.to_string(), value.to_string()))
}

/// 去掉值两端的双引号（`"..."` → `...`）。
pub fn unquote(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

/// 解析无符号 64 位整数。
pub fn parse_u64(value: &str) -> Option<u64> {
    value.trim().parse::<u64>().ok()
}

/// 解析 f32。
pub fn parse_f32(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok()
}

/// 解析布尔（`true` / `false`）。
pub fn parse_bool(value: &str) -> Option<bool> {
    match value.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// 解析 SII 的 `placement` 三元组。
///
/// 形如 `(&c723b9e9, &42cc4600, &c718f7c1) (&bf3504f1; 0, &bf3504f3, 0)`：
/// 第一组括号里的三个分量是位置，`&` 前缀表示把十六进制当作 IEEE-754 位模式，
/// 否则按十进制浮点解析。返回 `(位置数组, 原始字符串)`。
pub fn parse_placement(raw: &str) -> Option<([f32; 3], String)> {
    let start = raw.find('(')?;
    let end = raw[start..].find(')')? + start;
    let inner = &raw[start + 1..end];
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() != 3 {
        return None;
    }
    let mut out = [0f32; 3];
    for (i, part) in parts.iter().enumerate() {
        let token = part.trim();
        let value = if let Some(hex) = token.strip_prefix('&') {
            let bits = u32::from_str_radix(hex, 16).ok()?;
            f32::from_bits(bits)
        } else {
            token.parse::<f32>().ok()?
        };
        out[i] = value;
    }
    Some((out, raw.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_and_split_brace_headers() {
        let text = r#"
SiiNunit
{
portal_def : _nameless.16a.ddb0 {
 item_uid: 11599701694518788
 placement: (&c723b9e9, &42cc4600, &c718f7c1) (&bf3504f1; 0, &bf3504f3, 0)
 dlc_ids: 0
}

cargo_data: cargo.x_amail
{
	name: "Christmas Assorted Mail"
	volume: 1
	body_types[]: _scs_5_4x_il
	body_types[]: _scs_5_4x
}
}
"#;
        let blocks = parse_sii(text);
        assert_eq!(blocks.len(), 2);

        assert_eq!(blocks[0].kind, "portal_def");
        assert_eq!(blocks[0].name, "_nameless.16a.ddb0");
        assert_eq!(blocks[0].get("item_uid"), Some("11599701694518788"));

        assert_eq!(blocks[1].kind, "cargo_data");
        assert_eq!(blocks[1].name, "cargo.x_amail");
        assert_eq!(blocks[1].get("name"), Some("\"Christmas Assorted Mail\""));
        assert_eq!(
            blocks[1].get_all("body_types"),
            vec!["_scs_5_4x_il", "_scs_5_4x"]
        );
    }

    #[test]
    fn unquote_strips_only_matching_double_quotes() {
        assert_eq!(unquote("\"hello\""), "hello");
        assert_eq!(unquote("bare"), "bare");
        assert_eq!(unquote("\""), "\"");
    }

    #[test]
    fn parses_hex_and_decimal_placement_components() {
        let (pos, raw) =
            parse_placement("(&c723b9e9, &42cc4600, &c718f7c1) (&bf3504f1; 0, &bf3504f3, 0)")
                .expect("placement");
        assert!(pos.iter().all(|v| v.is_finite()));
        assert!(raw.starts_with("(&c723b9e9"));
        // &42cc4600 == 102.137...
        assert!((pos[1] - 102.136_72).abs() < 0.01, "pos[1]={}", pos[1]);

        let (pos2, _) = parse_placement("(&c74bda3e, 60, &c6857040) (&bf7dcf54; 0, &3e05a8a8, 0)")
            .expect("mixed placement");
        assert!((pos2[1] - 60.0).abs() < 1e-6, "pos2[1]={}", pos2[1]);
    }

    #[test]
    fn bad_placement_returns_none_not_panic() {
        assert!(parse_placement("not a placement").is_none());
        assert!(parse_placement("(1, 2)").is_none());
        assert!(parse_placement("(zz, &1, 3)").is_none());
    }
}
