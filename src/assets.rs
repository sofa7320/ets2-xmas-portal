//! 本地自备资产的访问面。
//!
//! 具体字节由 `build.rs` 在编译期决定：资产存在则嵌入，不存在则为 `None`。本模块
//! 只提供稳定的读取函数与「是否可用」判定，让上层不必区分编译期/运行期。
//!
//! **仓库不携带任何 SCS 游戏资源或第三方 mod 数据。** 准备方法见 `docs/ASSETS.md`。

// 由 build.rs 生成到 OUT_DIR：三份 `Option<&[u8]>` 常量。
include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));

/// 1.57 原版 `ui/online/portal_teleport.sii` 原文；未提供时为 `None`。
///
/// 该文件是让引擎生成原生传送界面的前提，版权归 SCS Software。使用者需从自己
/// 合法持有的游戏归档中提取，因此**不随仓库分发**。
pub fn portal_teleport_sii() -> Option<&'static [u8]> {
    PORTAL_TELEPORT_SII
}

/// 传送界面的声明（字节数 + SHA-256 + 双语文本）；未提供时为 `None`。
pub fn ui_patch_json() -> Option<&'static [u8]> {
    UI_PATCH_JSON
}

/// 从地图 mod 解出的门配对；未提供时为 `None`。
pub fn portal_map_json() -> Option<&'static [u8]> {
    PORTAL_MAP_JSON
}

/// 三份资产是否齐全（生成伴随包与完整数据需要齐全）。
pub fn all_present() -> bool {
    portal_teleport_sii().is_some() && ui_patch_json().is_some() && portal_map_json().is_some()
}

/// 缺哪些资产（用于日志与测试跳过信息，返回人类可读的相对路径）。
pub fn missing() -> Vec<&'static str> {
    let mut out = Vec::new();
    if portal_teleport_sii().is_none() {
        out.push("ui/portal_teleport.sii");
    }
    if ui_patch_json().is_none() {
        out.push("ui-patch.json");
    }
    if portal_map_json().is_none() {
        out.push("portal-map.json");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 资产「有」时必须非空，「无」时读取必须返回 None —— 不允许出现空 `Some`。
    #[test]
    fn optional_assets_are_either_absent_or_non_empty() {
        for (name, value) in [
            ("ui/portal_teleport.sii", portal_teleport_sii()),
            ("ui-patch.json", ui_patch_json()),
            ("portal-map.json", portal_map_json()),
        ] {
            if let Some(bytes) = value {
                assert!(!bytes.is_empty(), "{name} 被嵌入但为空");
            }
        }
    }

    /// `missing()` 与逐项判定的结果必须一致。
    #[test]
    fn missing_lists_exactly_the_absent_assets() {
        let expected: Vec<&str> = [
            ("ui/portal_teleport.sii", portal_teleport_sii().is_none()),
            ("ui-patch.json", ui_patch_json().is_none()),
            ("portal-map.json", portal_map_json().is_none()),
        ]
        .into_iter()
        .filter_map(|(name, absent)| absent.then_some(name))
        .collect();
        assert_eq!(missing(), expected);
        assert_eq!(all_present(), expected.is_empty());
    }
}