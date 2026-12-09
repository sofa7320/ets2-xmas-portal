//! 版本探测与兼容分级。
//!
//! 把游戏版本串解析成 `(major, minor, patch)`，并按已知兼容区间分级：
//!
//! * `1.62.3.*` → `Tier1`（全功能：传送 + 货物）；
//! * `1.60.* | 1.61.*` → `Tier2`（传送启用，货物仅探测）；
//! * 其余（含解析失败） → `Unsupported`（只留日志与卸载路径）。
//!
//! 版本号不写死在传送逻辑里：`classify` 是唯一的分级入口，`1.2`/`2.2` 等任务
//! 只消费它的结果。

/// 兼容档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatTier {
    /// 1.62.3.*：传送 + 货物全功能。
    Tier1,
    /// 1.60.* / 1.61.*：传送启用，货物只探测。
    Tier2,
    /// 其余版本或无法解析：不装任何能力。
    Unsupported,
}

/// 一个档位对应的能力集合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureSet {
    pub portal: bool,
    pub cargo: bool,
    pub overlay: bool,
}

impl CompatTier {
    /// 档位到能力的固定映射（属性 3 的「分级不漏」依据）。
    pub fn features(self) -> FeatureSet {
        match self {
            CompatTier::Tier1 => FeatureSet {
                portal: true,
                cargo: true,
                overlay: false,
            },
            CompatTier::Tier2 => FeatureSet {
                portal: true,
                cargo: false,
                overlay: false,
            },
            CompatTier::Unsupported => FeatureSet {
                portal: false,
                cargo: false,
                overlay: false,
            },
        }
    }

    /// 日志里用的稳定短名（`tier1` / `tier2` / `unsupported`）。
    pub fn as_str(self) -> &'static str {
        match self {
            CompatTier::Tier1 => "tier1",
            CompatTier::Tier2 => "tier2",
            CompatTier::Unsupported => "unsupported",
        }
    }
}

/// 解析版本串的前三段为 `(major, minor, patch)`。
///
/// 容忍尾部的构建后缀（Steam 版 `1.62.3.3s` → `(1, 62, 3)`）；少于三段或前
/// 三段里出现非数字，返回 `None`。
pub fn parse_version(input: &str) -> Option<(u32, u32, u32)> {
    let mut parts = Vec::new();
    for segment in input.trim().split('.') {
        let digits: String = segment.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return None;
        }
        parts.push(digits.parse::<u32>().ok()?);
        if parts.len() == 3 {
            break;
        }
    }
    if parts.len() == 3 {
        Some((parts[0], parts[1], parts[2]))
    } else {
        None
    }
}

/// 对已解析的三元组分级。
pub fn classify_parsed((major, minor, patch): (u32, u32, u32)) -> CompatTier {
    if major == 1 && minor == 62 && patch == 3 {
        CompatTier::Tier1
    } else if major == 1 && (minor == 60 || minor == 61) {
        CompatTier::Tier2
    } else {
        CompatTier::Unsupported
    }
}

/// 对版本串分级；无法解析即 `Unsupported`（不猜、不装钩子）。
pub fn classify(input: &str) -> CompatTier {
    match parse_version(input) {
        Some(triple) => classify_parsed(triple),
        None => CompatTier::Unsupported,
    }
}

/// 一个启动决策：分级 + 能力集合 + 探测到的版本串。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootPlan {
    pub tier: CompatTier,
    pub features: FeatureSet,
    pub game_patch: String,
}

impl BootPlan {
    /// 该档位是否装配传送能力。
    pub fn portal_enabled(&self) -> bool {
        self.features.portal
    }

    /// 该档位是否装配货物能力。`Tier2` 下为 `false`（只探测）。
    pub fn cargo_enabled(&self) -> bool {
        self.features.cargo
    }

    /// 一条能作为 `event=plugin` 日志的证据行（不含时间戳前缀）。
    ///
    /// * `Tier1`：`game_patch=<v> compat=tier1 portal=enabled cargo=enabled`
    /// * `Tier2`：`game_patch=<v> compat=tier2 portal=enabled cargo=probe_only reason=CargoProbeOnly`
    /// * `Unsupported`：`game_patch=<v> compat=unsupported reason=UnsupportedGameVersion`
    pub fn evidence_detail(&self) -> String {
        match self.tier {
            CompatTier::Tier1 => format!(
                "plugin={} game_patch={} compat=tier1 portal=enabled cargo=enabled result=ok",
                crate::PLUGIN_NAME,
                self.game_patch
            ),
            CompatTier::Tier2 => format!(
                "plugin={} game_patch={} compat=tier2 portal=enabled cargo=probe_only reason=CargoProbeOnly result=ok",
                crate::PLUGIN_NAME,
                self.game_patch
            ),
            CompatTier::Unsupported => format!(
                "plugin={} game_patch={} compat=unsupported reason=UnsupportedGameVersion result=ok",
                crate::PLUGIN_NAME,
                self.game_patch
            ),
        }
    }
}

/// 由探测到的版本串生成启动决策。
pub fn plan_for(game_patch: &str) -> BootPlan {
    let tier = classify(game_patch);
    BootPlan {
        tier,
        features: tier.features(),
        game_patch: game_patch.to_string(),
    }
}

/// 把启动决策写进日志（`event=plugin`），并返回该决策。
pub fn log_boot_decision(journal: &crate::journal::Journal, game_patch: &str) -> BootPlan {
    let plan = plan_for(game_patch);
    journal.log_line("plugin", &plan.evidence_detail());
    plan
}


#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn table_driven_classify() {
        // 目标版本 → Tier1（含 Steam 构建后缀）。
        assert_eq!(classify("1.62.3.3"), CompatTier::Tier1);
        assert_eq!(classify("1.62.3.3s"), CompatTier::Tier1);
        assert_eq!(classify("1.62.3"), CompatTier::Tier1);
        // 1.60.* / 1.61.* → Tier2。
        assert_eq!(classify("1.60.0.91"), CompatTier::Tier2);
        assert_eq!(classify("1.60.1.0"), CompatTier::Tier2);
        assert_eq!(classify("1.61.0.248s"), CompatTier::Tier2);
        assert_eq!(classify("1.61.1.9"), CompatTier::Tier2);
        // 其余 1.62.x → Unsupported（只有 1.62.3 是 Tier1）。
        assert_eq!(classify("1.62.0.10"), CompatTier::Unsupported);
        assert_eq!(classify("1.62.2.1"), CompatTier::Unsupported);
        assert_eq!(classify("1.62.4.0"), CompatTier::Unsupported);
        // 更老/更新版本 → Unsupported。
        assert_eq!(classify("1.57.1.0"), CompatTier::Unsupported);
        assert_eq!(classify("1.59.1.3"), CompatTier::Unsupported);
        assert_eq!(classify("2.0.0"), CompatTier::Unsupported);
        assert_eq!(classify("1.63.0.0"), CompatTier::Unsupported);
        // 无法解析 → Unsupported，不 panic。
        assert_eq!(classify(""), CompatTier::Unsupported);
        assert_eq!(classify("abc"), CompatTier::Unsupported);
        assert_eq!(classify("1.62"), CompatTier::Unsupported);
    }

    #[test]
    fn parse_version_tolerates_suffix_and_rejects_short() {
        assert_eq!(parse_version("1.62.3.3"), Some((1, 62, 3)));
        assert_eq!(parse_version("  1.62.3.3s "), Some((1, 62, 3)));
        assert_eq!(parse_version("1.62"), None);
        assert_eq!(parse_version("v1.62.3"), None);
        assert_eq!(parse_version(""), None);
    }

    fn temp_journal(tag: &str) -> (std::path::PathBuf, crate::journal::Journal) {
        let mut dir = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        dir.push(format!("ets2xp_boot_{tag}_{}_{}", std::process::id(), nanos));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ets2_xmas_portal.log");
        (dir, crate::journal::Journal::new(path, crate::journal::LOG_MAX_BYTES))
    }

    #[test]
    fn three_tiers_each_produce_one_evidence_line() {
        // Tier1：全功能，写 game_patch=1.62.3.3 compat=tier1。
        let (dir1, j1) = temp_journal("t1");
        let p1 = log_boot_decision(&j1, "1.62.3.3");
        assert_eq!(p1.tier, CompatTier::Tier1);
        assert!(p1.portal_enabled() && p1.cargo_enabled());
        let t1 = std::fs::read_to_string(j1.path()).unwrap();
        assert!(t1.contains("event=plugin"), "{t1}");
        assert!(
            t1.contains("game_patch=1.62.3.3 compat=tier1 portal=enabled cargo=enabled"),
            "{t1}"
        );
        let _ = std::fs::remove_dir_all(&dir1);

        // Tier2：传送启用、货物只探测。
        let (dir2, j2) = temp_journal("t2");
        let p2 = log_boot_decision(&j2, "1.61.1.9");
        assert_eq!(p2.tier, CompatTier::Tier2);
        assert!(p2.portal_enabled() && !p2.cargo_enabled());
        let t2 = std::fs::read_to_string(j2.path()).unwrap();
        assert!(
            t2.contains("compat=tier2 portal=enabled cargo=probe_only reason=CargoProbeOnly"),
            "{t2}"
        );
        let _ = std::fs::remove_dir_all(&dir2);

        // Unsupported：不装能力。
        let (dir3, j3) = temp_journal("t3");
        let p3 = log_boot_decision(&j3, "1.63.0.0");
        assert_eq!(p3.tier, CompatTier::Unsupported);
        assert!(!p3.portal_enabled() && !p3.cargo_enabled());
        let t3 = std::fs::read_to_string(j3.path()).unwrap();
        assert!(
            t3.contains("compat=unsupported reason=UnsupportedGameVersion"),
            "{t3}"
        );
        let _ = std::fs::remove_dir_all(&dir3);
    }

    proptest! {
        /// 属性 3：版本分级单调不漏。任取 (major, minor, patch)，分级结果对应
        /// 的能力集合严格满足 tier1⇒portal∧cargo；tier2⇒portal∧¬cargo；
        /// unsupported⇒¬portal∧¬cargo，且三档互斥（返回值必为其中之一）。
        #[test]
        fn prop_tier_feature_mapping_is_exclusive_and_total(
            major in 0u32..=30,
            minor in 0u32..=200,
            patch in 0u32..=200,
        ) {
            let tier = classify_parsed((major, minor, patch));
            let f = tier.features();
            match tier {
                CompatTier::Tier1 => prop_assert!(f.portal && f.cargo),
                CompatTier::Tier2 => prop_assert!(f.portal && !f.cargo),
                CompatTier::Unsupported => prop_assert!(!f.portal && !f.cargo),
            }
            // tier1 与 tier2 互斥：只有 1.62.3 是 tier1。
            if tier == CompatTier::Tier1 {
                prop_assert_eq!((major, minor, patch), (1, 62, 3));
            }
            if tier == CompatTier::Tier2 {
                prop_assert!(major == 1 && (minor == 60 || minor == 61));
            }
        }

        /// 属性 3（补充）：从三元组拼回的版本串必须解析回同一三元组并给出同一档位。
        #[test]
        fn prop_roundtrip_parse_and_classify(
            major in 0u32..=21,
            minor in 0u32..=99,
            patch in 0u32..=99,
        ) {
            let text = format!("{major}.{minor}.{patch}");
            prop_assert_eq!(parse_version(&text), Some((major, minor, patch)));
            prop_assert_eq!(classify(&text), classify_parsed((major, minor, patch)));
        }

        /// 任意字符串都不 panic，且分级总是三选一（不漏）。
        #[test]
        fn prop_classify_is_total_on_arbitrary_strings(s in "\\PC{0,24}") {
            let tier = classify(&s);
            prop_assert!(matches!(
                tier,
                CompatTier::Tier1 | CompatTier::Tier2 | CompatTier::Unsupported
            ));
        }
    }
}
