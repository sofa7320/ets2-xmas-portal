//! 传送门数据解析：`portal_def`（门位置）与 `company_portals_def`（配对）。
//!
//! 数据源是 mod 的 `def/europe.wotr_portals.sii` 与
//! `def/europe.wotr_company_portals.sii`。产出两份注册表：
//!
//! * [`PortalDefRegistry`]：`item_uid` → 位置（重复 `item_uid` 丢弃后者，记
//!   `DuplicatePortalUid`）；
//! * [`PortalRegistry`]：`(source_uid, destination_uid)` 配对列表 + 双向索引，
//!   `pair_for(uid)` 同时支持源端与目的端查询（属性 1 的对称性）。
//!
//! 「丢弃后者」按 mod 文件顺序：后出现的同 uid 条目覆盖先出现的。

use std::collections::HashMap;

use crate::sii::{self, Block};

/// 一条传送门位置定义。
#[derive(Debug, Clone, PartialEq)]
pub struct PortalDef {
    pub item_uid: u64,
    /// 位置三元组（世界坐标，来自 `placement` 的第一组括号）。
    pub position: [f32; 3],
    /// `placement` 原文。
    pub placement: String,
}

/// 一条传送配对。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalPair {
    pub source_uid: u64,
    pub destination_uid: u64,
    pub destination_path_first_node_uid: Option<u64>,
    pub forward: bool,
    pub company: String,
    pub city: String,
}

/// `item_uid` → 位置。
#[derive(Debug, Clone, Default)]
pub struct PortalDefRegistry {
    defs: HashMap<u64, PortalDef>,
    pub duplicates_dropped: usize,
}

impl PortalDefRegistry {
    /// 解析 `portal_def` 块；重复 `item_uid` 丢弃后者并计数。
    pub fn from_blocks(blocks: &[Block]) -> Self {
        let mut defs = HashMap::new();
        let mut duplicates_dropped = 0;
        for block in blocks.iter().filter(|b| b.kind == "portal_def") {
            let Some(uid) = block.get("item_uid").and_then(sii::parse_u64) else {
                continue;
            };
            let placement_raw = block.get("placement").unwrap_or("").to_string();
            let position = sii::parse_placement(&placement_raw)
                .map(|(pos, _)| pos)
                .unwrap_or([0.0, 0.0, 0.0]);
            let def = PortalDef {
                item_uid: uid,
                position,
                placement: placement_raw,
            };
            if defs.insert(uid, def).is_some() {
                // 后出现的覆盖先出现的：记一次重复。
                duplicates_dropped += 1;
            }
        }
        Self {
            defs,
            duplicates_dropped,
        }
    }

    pub fn get(&self, uid: u64) -> Option<&PortalDef> {
        self.defs.get(&uid)
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// `DuplicatePortalUid` 日志明细；无重复时返回 `None`。
    pub fn duplicate_log_detail(&self) -> Option<String> {
        if self.duplicates_dropped == 0 {
            None
        } else {
            Some(format!(
                "plugin={} reason=DuplicatePortalUid dropped={} kept={}",
                crate::PLUGIN_NAME,
                self.duplicates_dropped,
                self.defs.len()
            ))
        }
    }
}

/// 传送配对注册表：配对列表 + 双向 uid 索引。
#[derive(Debug, Clone, Default)]
pub struct PortalRegistry {
    pairs: Vec<PortalPair>,
    by_uid: HashMap<u64, Vec<usize>>,
}

impl PortalRegistry {
    /// 解析 `company_portals_def` 块；按 `(source,destination)` 去重，保留首次出现
    /// 的公司/城市元数据。
    pub fn from_blocks(blocks: &[Block]) -> Self {
        let mut pairs: Vec<PortalPair> = Vec::new();
        let mut seen: HashMap<(u64, u64), usize> = HashMap::new();
        for block in blocks.iter().filter(|b| b.kind == "company_portals_def") {
            let Some(source_uid) = block.get("source_portal_uid").and_then(sii::parse_u64) else {
                continue;
            };
            let Some(destination_uid) = block.get("destination_portal_uid").and_then(sii::parse_u64)
            else {
                continue;
            };
            let key = (source_uid, destination_uid);
            if seen.contains_key(&key) {
                continue;
            }
            let pair = PortalPair {
                source_uid,
                destination_uid,
                destination_path_first_node_uid: block
                    .get("destination_path_first_node_uid")
                    .and_then(sii::parse_u64),
                forward: block
                    .get("destination_path_first_node_forward")
                    .and_then(sii::parse_bool)
                    .unwrap_or(true),
                company: sii::unquote(block.get("company").unwrap_or("")),
                city: sii::unquote(block.get("city").unwrap_or("")),
            };
            seen.insert(key, pairs.len());
            pairs.push(pair);
        }

        let mut by_uid: HashMap<u64, Vec<usize>> = HashMap::new();
        for (index, pair) in pairs.iter().enumerate() {
            by_uid.entry(pair.source_uid).or_default().push(index);
            if pair.destination_uid != pair.source_uid {
                by_uid.entry(pair.destination_uid).or_default().push(index);
            }
        }
        Self { pairs, by_uid }
    }

    /// 配对列表长度。
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// 所有配对。
    pub fn pairs(&self) -> &[PortalPair] {
        &self.pairs
    }

    /// 以 `uid` 为源端或目的端的全部配对（可能多条）。
    pub fn pairs_for(&self, uid: u64) -> Vec<&PortalPair> {
        self.by_uid
            .get(&uid)
            .map(|indices| indices.iter().map(|&i| &self.pairs[i]).collect())
            .unwrap_or_default()
    }

    /// 单值查询：若 `uid` 恰好只有一条配对，返回它；未知或歧义返回 `None`。
    ///
    /// 属性 1 的对称性用 [`Self::pairs_for`] 表达；本方法服务「一个 uid 一条
    /// 落点」的常见路径（例如公司门），歧义时 fail-closed 到 `None` 让调用方走
    /// `UnknownPortal`/人工决策，而不是随意挑一条。
    pub fn pair_for(&self, uid: u64) -> Option<&PortalPair> {
        let list = self.pairs_for(uid);
        if list.len() == 1 {
            Some(list[0])
        } else {
            None
        }
    }

    /// 另一端的 uid：从源端查给目的端，从目的端查给源端；歧义/未知返回 `None`。
    pub fn opposite_uid(&self, uid: u64) -> Option<u64> {
        self.pair_for(uid).map(|pair| {
            if pair.source_uid == uid {
                pair.destination_uid
            } else {
                pair.source_uid
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::ZipArchive;
    use std::path::PathBuf;

    /// 可选的 SII 探针缓存目录：由环境变量 `ETS2_TEST_SII_PROBE_DIR` 指定。
    fn probe_text(name: &str) -> Option<String> {
        let dir = PathBuf::from(std::env::var_os("ETS2_TEST_SII_PROBE_DIR")?);
        let file = match name {
            "portals" => dir.join("def_europe.wotr_portals.sii"),
            "company" => dir.join("def_europe.wotr_company_portals.sii"),
            _ => return None,
        };
        std::fs::read_to_string(file).ok()
    }

    /// 可选的圣诞地图 mod zip：由环境变量 `ETS2_TEST_MOD_ZIP` 指定。
    fn mod_zip() -> Option<PathBuf> {
        let path = PathBuf::from(std::env::var_os("ETS2_TEST_MOD_ZIP")?);
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    /// 优先读探针缓存；没有就从模组 zip 现取。
    fn load(name_in_zip: &str, probe_key: &str) -> Option<String> {
        if let Some(text) = probe_text(probe_key) {
            return Some(text);
        }
        let path = mod_zip()?;
        let mut zip = ZipArchive::open(&path).ok()?;
        zip.read_text(name_in_zip)
    }

    #[test]
    fn parses_real_portal_and_company_files() {
        // 真实数据只在真机取证环境里可得：缺探针缓存与 mod zip 时明确跳过，
        // 而不是让纯净环境里的 clone 直接失败。
        let (Some(portals), Some(company)) = (
            load("def/europe.wotr_portals.sii", "portals"),
            load("def/europe.wotr_company_portals.sii", "company"),
        ) else {
            eprintln!(
                "skip: real portal files not available (set ETS2_TEST_SII_PROBE_DIR or ETS2_TEST_MOD_ZIP)"
            );
            return;
        };

        let defs = PortalDefRegistry::from_blocks(&sii::parse_sii(&portals));
        assert!(!defs.is_empty(), "portal_def registry should be non-empty");
        // 每个位置都应有限且来自 placement。
        for def in defs.defs.values() {
            assert!(def.position.iter().all(|v| v.is_finite()));
        }
        // 真实数据里存在重复 item_uid，应被丢弃并计数。
        assert!(
            defs.duplicates_dropped > 0,
            "real portal file has duplicate item_uids"
        );

        let registry = PortalRegistry::from_blocks(&sii::parse_sii(&company));
        assert!(!registry.is_empty(), "portal pairs should be non-empty");
        // 字段非空：配对至少有 source/destination，且第一条有 company/city。
        let first = &registry.pairs()[0];
        assert!(!first.company.is_empty() && !first.city.is_empty(), "{first:?}");
        assert!(first.destination_path_first_node_uid.is_some(), "{first:?}");
    }

    #[test]
    fn duplicate_item_uid_drops_later_and_is_loggable() {
        let text = r#"
SiiNunit
{
portal_def : a {
 item_uid: 1
 placement: (&3f800000, 0, 0) (0; 0, 0, 0)
}
portal_def : b {
 item_uid: 1
 placement: (&40000000, 0, 0) (0; 0, 0, 0)
}
portal_def : c {
 item_uid: 2
 placement: (&40400000, 0, 0) (0; 0, 0, 0)
}
}
"#;
        let defs = PortalDefRegistry::from_blocks(&sii::parse_sii(text));
        assert_eq!(defs.len(), 2);
        assert_eq!(defs.duplicates_dropped, 1);
        // 后出现的（2.0）覆盖先出现的（1.0）。
        assert!((defs.get(1).unwrap().position[0] - 2.0).abs() < 1e-6);
        let detail = defs.duplicate_log_detail().expect("log detail");
        assert!(detail.contains("reason=DuplicatePortalUid"), "{detail}");
    }

    #[test]
    fn dedupes_pairs_and_indexes_both_ends() {
        let text = r#"
SiiNunit {
company_portals_def : p1 {
 company: ai
 city: nis
 source_portal_uid: 100
 destination_portal_uid: 200
 destination_path_first_node_uid: 300
 destination_path_first_node_forward: true
}
company_portals_def : p1dup {
 company: ai
 city: nis
 source_portal_uid: 100
 destination_portal_uid: 200
 destination_path_first_node_uid: 300
 destination_path_first_node_forward: true
}
company_portals_def : p2 {
 company: fle
 city: bre
 source_portal_uid: 200
 destination_portal_uid: 100
 destination_path_first_node_uid: 999
 destination_path_first_node_forward: false
}
company_portals_def : selfloop {
 company: z
 city: z
 source_portal_uid: 500
 destination_portal_uid: 500
}
}
"#;
        let registry = PortalRegistry::from_blocks(&sii::parse_sii(text));
        // 3 条 unique pairs (100->200, 200->100, 500->500)；重复的 p1dup 被丢。
        assert_eq!(registry.len(), 3);
        // 属性 1：同一个 pair 的源端与目的端都查得到，且指向同一条。
        let from_src = registry.pairs_for(100);
        let from_dst = registry.pairs_for(200);
        assert!(from_src.iter().any(|p| p.source_uid == 100 && p.destination_uid == 200));
        assert!(from_dst.iter().any(|p| p.source_uid == 100 && p.destination_uid == 200));
        // 100 有两条配对（100->200 与 200->100），单值查询应 fail-closed 到 None。
        assert!(registry.pair_for(100).is_none());
        // 自环只索引一次。
        assert_eq!(registry.pairs_for(500).len(), 1);
        assert_eq!(registry.pairs_for(500)[0].source_uid, 500);
    }

    proptest::proptest! {
        /// 属性 1：传送配对解析的对称性。任取一组 (source,destination) 配对，
        /// 构造注册表后，每条配对的两个端点都能通过 pairs_for 查到该配对
        /// （即 pair_for 的索引对源端与目的端一视同仁）。
        #[test]
        fn prop_pair_indexing_is_symmetric(
            pairs in proptest::collection::vec((1u64..200, 1u64..200), 0..30),
        ) {
            let mut blocks = Vec::new();
            for (index, (source, destination)) in pairs.iter().enumerate() {
                let mut block = Block {
                    kind: "company_portals_def".to_string(),
                    name: format!("p{index}"),
                    fields: Vec::new(),
                };
                block.fields.push(("company".to_string(), "c".to_string()));
                block.fields.push(("city".to_string(), "t".to_string()));
                block.fields.push(("source_portal_uid".to_string(), source.to_string()));
                block.fields.push(("destination_portal_uid".to_string(), destination.to_string()));
                blocks.push(block);
            }
            let registry = PortalRegistry::from_blocks(&blocks);
            for pair in registry.pairs() {
                let src_hit = registry
                    .pairs_for(pair.source_uid)
                    .into_iter()
                    .any(|p| p.source_uid == pair.source_uid && p.destination_uid == pair.destination_uid);
                let dst_hit = registry
                    .pairs_for(pair.destination_uid)
                    .into_iter()
                    .any(|p| p.source_uid == pair.source_uid && p.destination_uid == pair.destination_uid);
                proptest::prop_assert!(src_hit, "source {} must index its pair", pair.source_uid);
                proptest::prop_assert!(dst_hit, "destination {} must index its pair", pair.destination_uid);
            }
        }
    }
}
