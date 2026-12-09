//! 字符串 needle 扫描 + 十六进制通配签名匹配。
//!
//! 锚点定位靠两类扫描：
//!
//! * [`find_string`]：在字节里找某个 UTF-8 needle 的所有出现（可限制在若干字节
//!   区间内，例如只扫 `.text`/`.rdata`）；
//! * [`Signature::parse`] + [`find_signature`]：按 `48 8B ?? E8` 这种十六进制通配
//!   模式找代码，返回所有命中起点。
//!
//! 空 needle/空签名、坏 token 返回结构化错误，不 panic。

use std::fmt;
use std::ops::Range;

/// 签名扫描错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureError {
    Empty,
    BadToken(String),
}

impl fmt::Display for SignatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignatureError::Empty => write!(f, "签名为空"),
            SignatureError::BadToken(token) => write!(f, "非法 sign token：{token}"),
        }
    }
}

impl std::error::Error for SignatureError {}

/// 一个字节模式：`Some(byte)` 精确匹配，`None` 通配 `??`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub tokens: Vec<Option<u8>>,
}

impl Signature {
    /// 解析空格分隔的十六进制模式，`??`/`?` 表示通配。
    pub fn parse(pattern: &str) -> Result<Self, SignatureError> {
        let mut tokens = Vec::new();
        for token in pattern.split_whitespace() {
            if token == "??" || token == "?" {
                tokens.push(None);
            } else if token.len() == 2 {
                let byte = u8::from_str_radix(token, 16)
                    .map_err(|_| SignatureError::BadToken(token.to_string()))?;
                tokens.push(Some(byte));
            } else {
                return Err(SignatureError::BadToken(token.to_string()));
            }
        }
        if tokens.is_empty() {
            return Err(SignatureError::Empty);
        }
        Ok(Self { tokens })
    }

    /// 模式长度（字节数）。
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    /// 在 `haystack` 的 `[start, end)` 里是否从 `at` 起匹配。
    fn matches_at(&self, haystack: &[u8], at: usize) -> bool {
        if at + self.tokens.len() > haystack.len() {
            return false;
        }
        for (offset, token) in self.tokens.iter().enumerate() {
            if let Some(expected) = token {
                if haystack[at + offset] != *expected {
                    return false;
                }
            }
        }
        true
    }
}

/// 在整段字节里找 needle 的所有出现起点。
pub fn find_string(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let mut hits = Vec::new();
    if needle.is_empty() || needle.len() > haystack.len() {
        return hits;
    }
    let last_start = haystack.len() - needle.len();
    let mut index = 0;
    while index <= last_start {
        if &haystack[index..index + needle.len()] == needle {
            hits.push(index);
            // 允许重叠：前进一个字节。
            index += 1;
        } else {
            index += 1;
        }
    }
    hits
}

/// 只在给定区间集合里找 needle（区间可以重叠；结果按起点去重排序）。
pub fn find_string_in_ranges(
    haystack: &[u8],
    needle: &[u8],
    ranges: &[Range<usize>],
) -> Vec<usize> {
    let mut hits = Vec::new();
    for range in ranges {
        let end = range.end.min(haystack.len());
        if range.start >= end || needle.len() > end - range.start {
            continue;
        }
        for offset in find_string(&haystack[range.start..end], needle) {
            hits.push(range.start + offset);
        }
    }
    hits.sort_unstable();
    hits.dedup();
    hits
}

/// 找签名所有命中的起点。
pub fn find_signature(haystack: &[u8], signature: &Signature) -> Vec<usize> {
    let mut hits = Vec::new();
    if signature.is_empty() || signature.len() > haystack.len() {
        return hits;
    }
    let last_start = haystack.len() - signature.len();
    for at in 0..=last_start {
        if signature.matches_at(haystack, at) {
            hits.push(at);
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 可选的 `eurotrucks2.exe`：由环境变量 `ETS2_TEST_GAME_DIR` 指定其所在游戏目录。
    fn eurotrucks2() -> Option<PathBuf> {
        let root = PathBuf::from(std::env::var_os("ETS2_TEST_GAME_DIR")?);
        let path = root.join("bin").join("win_x64").join("eurotrucks2.exe");
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    #[test]
    fn finds_known_needle_counts_in_eurotrucks2() {
        let Some(path) = eurotrucks2() else {
            eprintln!("skip: eurotrucks2.exe not present");
            return;
        };
        let bytes = std::fs::read(&path).expect("read exe");
        let portal_teleport = find_string(&bytes, b"portal_teleport");
        let company = find_string(&bytes, b"company_portals_def");
        let portal_def = find_string(&bytes, b"portal_def");
        assert_eq!(portal_teleport.len(), 4, "portal_teleport hits");
        assert_eq!(company.len(), 6, "company_portals_def hits");
        assert_eq!(portal_def.len(), 33, "portal_def hits");
        // 命中起点都在有效范围内且单调。
        assert!(portal_teleport.windows(2).all(|w| w[0] < w[1]));
        assert!(portal_teleport.iter().all(|&at| at + 15 <= bytes.len()));
    }

    #[test]
    fn signature_parses_and_matches_with_wildcards() {
        let sig = Signature::parse("48 8B ?? E8").expect("parse");
        assert_eq!(sig.len(), 4);
        let haystack = [0x00, 0x48, 0x8B, 0x11, 0xE8, 0xFF, 0x48, 0x8B, 0x22, 0xE8];
        let hits = find_signature(&haystack, &sig);
        assert_eq!(hits, vec![1, 6]);
    }

    #[test]
    fn bad_signatures_are_structured_errors() {
        assert_eq!(Signature::parse(""), Err(SignatureError::Empty));
        assert_eq!(Signature::parse("   "), Err(SignatureError::Empty));
        assert!(matches!(Signature::parse("4"), Err(SignatureError::BadToken(_))));
        assert!(matches!(Signature::parse("ZZ"), Err(SignatureError::BadToken(_))));
        assert!(matches!(Signature::parse("123"), Err(SignatureError::BadToken(_))));
    }

    #[test]
    fn empty_needle_returns_no_hits() {
        assert!(find_string(b"anything", b"").is_empty());
        let sig = Signature { tokens: vec![] };
        assert!(find_signature(b"anything", &sig).is_empty());
    }

    #[test]
    fn range_limited_search_only_scans_given_ranges() {
        let haystack = b"AAAAportal_defBBBBportal_defCCCC";
        let all = find_string(haystack, b"portal_def");
        assert_eq!(all.len(), 2);
        // 只扫后半段，只应命中第二个。
        let ranges: Vec<std::ops::Range<usize>> = std::iter::once(12..haystack.len()).collect();
        let half = find_string_in_ranges(haystack, b"portal_def", &ranges);
        assert_eq!(half, vec![all[1]]);
    }
}
