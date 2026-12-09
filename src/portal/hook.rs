//! 传送门运行时挂钩：在锚点调用点提供原生界面与 E 键入口。
//!
//! # 挂钩方式
//!
//! 需求 1.1 要的是「引擎自带的门交互提示」，所以挂钩必须落在引擎自己的
//! `portal_ui_lookup` / `portal_activate` 调用点，而不是自绘 UI。实现上采用
//! **数据槽指针替换**：锚点解析出来的地址是一个「函数指针槽」，我们把槽里原有的
//! 指向替换成一个只做寄存器/参数搬运的转跳桩（由运行时提供），从而不改动引擎的
//! 代码页（不写 `.text`，只改一份可写的数据槽）。
//!
//! 本模块只负责：
//!
//! 1. 从 [`AnchorSet`] 生成挂钩计划 [`PortalHookPlan`]，锚点缺失即 fail-closed；
//! 2. 通过 [`SlotStore`] 读写数据槽（安装 = 换入替换指针，卸载 = 换回原指针）；
//! 3. 产出 `event=anchor`/`event=teleport` 日志行。
//!
//! [`SlotStore`] 抽象出「按地址读写 8 字节」，Windows 下由 [`InProcessSlot`] 用
//! `VirtualProtect` + 指针写实现；单元测试用内存表验证换入/换回语义，不需要游戏。

use crate::probe::anchor::{Address, AnchorSet};
use crate::probe::image::PeSection;

/// 挂钩错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookError {
    /// 锚点缺失，能力不装。
    AnchorMissing(&'static str),
    /// 读数据槽失败。
    ReadFailed,
    /// 写数据槽失败。
    WriteFailed,
    /// 平台不支持运行期挂钩。
    Unsupported,
}

impl std::fmt::Display for HookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HookError::AnchorMissing(name) => write!(f, "锚点缺失：{name}"),
            HookError::ReadFailed => write!(f, "读数据槽失败"),
            HookError::WriteFailed => write!(f, "写数据槽失败"),
            HookError::Unsupported => write!(f, "当前平台不支持挂钩"),
        }
    }
}

impl std::error::Error for HookError {}

/// 按地址读写 8 字节的数据槽。
pub trait SlotStore {
    fn read(&self, address: u64) -> Option<u64>;
    fn write(&self, address: u64, value: u64) -> bool;
}

/// 一个已安装的挂钩：记下槽地址与原值，供卸载时换回。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook {
    pub name: &'static str,
    pub slot_address: u64,
    pub original_value: u64,
    pub replacement_value: u64,
    pub installed: bool,
}

/// 从锚点集合生成的挂钩计划。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortalHookPlan {
    pub portal_ui_lookup: Option<Address>,
    pub portal_activate: Option<Address>,
    /// 缺失的锚点名（决定哪些钩子不装）。
    pub missing: Vec<&'static str>,
}

impl PortalHookPlan {
    /// 从锚点集合推导；任一传送锚点缺失就把它列为 missing。
    pub fn from_anchors(anchors: &AnchorSet) -> Self {
        let mut missing = Vec::new();
        if anchors.portal_ui_lookup.is_none() {
            missing.push("portal_ui_lookup");
        }
        if anchors.portal_activate.is_none() {
            missing.push("portal_activate");
        }
        Self {
            portal_ui_lookup: anchors.portal_ui_lookup,
            portal_activate: anchors.portal_activate,
            missing,
        }
    }

    /// 两个锚点都在才允许装挂钩。
    pub fn is_ready(&self) -> bool {
        self.portal_ui_lookup.is_some() && self.portal_activate.is_some()
    }

    /// 供 `event=anchor` 日志用的明细（缺哪个列哪个）。
    pub fn log_detail(&self) -> String {
        format!(
            "plugin={} portal_ui_lookup={} portal_activate={} missing=[{}] result={}",
            crate::PLUGIN_NAME,
            self.portal_ui_lookup.is_some(),
            self.portal_activate.is_some(),
            self.missing.join(","),
            if self.is_ready() { "ok" } else { "degraded" }
        )
    }
}

/// 换入：读出槽原值，写入替换指针，返回可卸载的 [`Hook`]。
pub fn install<S: SlotStore>(
    store: &S,
    name: &'static str,
    slot: Address,
    replacement_value: u64,
) -> Result<Hook, HookError> {
    let original = store.read(slot.0).ok_or(HookError::ReadFailed)?;
    if !store.write(slot.0, replacement_value) {
        return Err(HookError::WriteFailed);
    }
    Ok(Hook {
        name,
        slot_address: slot.0,
        original_value: original,
        replacement_value,
        installed: true,
    })
}

/// 换回：把槽恢复成原值。
pub fn uninstall<S: SlotStore>(store: &S, hook: &mut Hook) -> Result<(), HookError> {
    if !hook.installed {
        return Ok(());
    }
    if !store.write(hook.slot_address, hook.original_value) {
        return Err(HookError::WriteFailed);
    }
    hook.installed = false;
    Ok(())
}

/// 安装完成的日志明细（`event=anchor`）。
pub fn installed_log_detail(hook: &Hook) -> String {
    format!(
        "plugin={} event=anchor anchor={} action=hook_installed slot=0x{:x} original=0x{:x} replacement=0x{:x} result=ok",
        crate::PLUGIN_NAME, hook.name, hook.slot_address, hook.original_value, hook.replacement_value
    )
}

/// 写入前置条件：该地址是否是一个「可安全写入的指针槽」。
///
/// 只读 PE 节区头，不碰内存。返回 `true` 当且仅当：
///
/// * `address >= module_base`（落在主模块映射范围内）；
/// * 落在某个节区内；
/// * 该节区含 `IMAGE_SCN_MEM_WRITE`（可写数据段，如 `.data`）；
/// * 该节区不含 `IMAGE_SCN_MEM_EXECUTE`（指针槽不应在 `.text`）。
///
/// `.rdata`（只读）与 `.text`（可执行不可写）都会返回 `false`，从根上挡住把指针
/// 写进字符串常量区。
pub fn is_slot_writable(address: u64, sections: &[PeSection], module_base: u64) -> bool {
    if address < module_base {
        return false;
    }
    let rva = address - module_base;
    let Some(section) = sections.iter().find(|section| {
        let start = section.rva;
        let end = section.rva + section.virtual_size.max(1) as u64;
        rva >= start && rva < end
    }) else {
        return false;
    };
    section.writable && !section.executable
}

// ---------------------------------------------------------------------------
// Windows 进程内数据槽实现：VirtualProtect 改保护 → 写指针 → 恢复保护。
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub struct InProcessSlot;

#[cfg(windows)]
impl SlotStore for InProcessSlot {
    fn read(&self, address: u64) -> Option<u64> {
        // 先确认可读，再按 8 字节读。
        crate::probe::image::read_checked(address, 8)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .map(u64::from_le_bytes)
    }

    fn write(&self, address: u64, value: u64) -> bool {
        use windows::Win32::System::Memory::{
            VirtualProtect, PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS,
        };
        let mut old = PAGE_PROTECTION_FLAGS(0);
        // SAFETY: address 是数据槽地址；临时放开为可读写，写回后恢复原保护。
        let ok = unsafe {
            VirtualProtect(
                address as *const _,
                std::mem::size_of::<u64>(),
                PAGE_EXECUTE_READWRITE,
                &mut old,
            )
        };
        if !ok.as_bool() {
            return false;
        }
        // SAFETY: 当前区间已可写，写入一个 u64。
        unsafe {
            std::ptr::write_volatile(address as *mut u64, value);
        }
        let mut restored = PAGE_PROTECTION_FLAGS(0);
        // SAFETY: 恢复原保护。
        let _ = unsafe {
            VirtualProtect(
                address as *const _,
                std::mem::size_of::<u64>(),
                old,
                &mut restored,
            )
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// 内存数据槽，验证换入/换回语义（与平台无关）。
    struct CellSlot(std::cell::RefCell<HashMap<u64, u64>>);
    impl SlotStore for CellSlot {
        fn read(&self, address: u64) -> Option<u64> {
            self.0.borrow().get(&address).copied()
        }
        fn write(&self, address: u64, value: u64) -> bool {
            match self.0.borrow_mut().get_mut(&address) {
                Some(slot) => {
                    *slot = value;
                    true
                }
                None => false,
            }
        }
    }

    fn anchors(ui: Option<u64>, activate: Option<u64>) -> AnchorSet {
        AnchorSet {
            portal_ui_lookup: ui.map(Address),
            portal_activate: activate.map(Address),
            cargo_market_slot: None,
            evidence: vec![],
            unresolved: vec![],
            untrusted: vec![],
        }
    }

    #[test]
    fn plan_ready_only_when_both_portal_anchors_present() {
        let ready = PortalHookPlan::from_anchors(&anchors(Some(0x1000), Some(0x2000)));
        assert!(ready.is_ready());
        assert!(ready.missing.is_empty());
        assert!(ready.log_detail().contains("result=ok"));

        let missing = PortalHookPlan::from_anchors(&anchors(Some(0x1000), None));
        assert!(!missing.is_ready());
        assert_eq!(missing.missing, vec!["portal_activate"]);
        assert!(missing.log_detail().contains("result=degraded"));
    }

    #[test]
    fn install_swaps_slot_and_uninstall_restores_original() {
        let mut map = HashMap::new();
        map.insert(0x1000u64, 0xAAAA_AAAAu64);
        let store = CellSlot(std::cell::RefCell::new(map));

        let mut hook = install(&store, "portal_ui_lookup", Address(0x1000), 0xDEAD_BEEF)
            .expect("install");
        assert_eq!(hook.original_value, 0xAAAA_AAAA);
        assert_eq!(store.read(0x1000), Some(0xDEAD_BEEF));
        assert!(hook.installed);

        uninstall(&store, &mut hook).expect("uninstall");
        assert_eq!(store.read(0x1000), Some(0xAAAA_AAAA), "original restored");
        assert!(!hook.installed);
    }

    #[test]
    fn install_on_missing_slot_fails_closed() {
        let store = CellSlot(std::cell::RefCell::new(HashMap::new()));
        let error = install(&store, "portal_activate", Address(0x9999), 1).unwrap_err();
        assert_eq!(error, HookError::ReadFailed);
    }

    #[test]
    fn installed_log_has_anchor_and_result() {
        let hook = Hook {
            name: "portal_ui_lookup",
            slot_address: 0x1000,
            original_value: 0xAAAA,
            replacement_value: 0xBBBB,
            installed: true,
        };
        let line = installed_log_detail(&hook);
        assert!(line.contains("event=anchor"), "{line}");
        assert!(line.contains("anchor=portal_ui_lookup"), "{line}");
        assert!(line.contains("result=ok"), "{line}");
    }

    fn section(
        name: &str,
        rva: u64,
        virtual_size: u32,
        writable: bool,
        executable: bool,
    ) -> PeSection {
        PeSection {
            name: name.to_string(),
            rva,
            virtual_size,
            raw_size: virtual_size,
            raw_ptr: 0,
            readable: true,
            executable,
            writable,
        }
    }

    /// 典型布局下的节区表：.text 可执行、.rdata 只读、.data 可写。
    fn typical_sections() -> Vec<PeSection> {
        vec![
            section(".text", 0x1000, 0x20000, false, true),
            section(".rdata", 0x21000, 0x40000, false, false),
            section(".data", 0x61000, 0x8000, true, false),
        ]
    }

    #[test]
    fn slot_in_rdata_is_not_writable() {
        let base = 0x1_4000_0000u64;
        // .rdata 起始 + 0x10：字符串常量区，必须判为不可信。
        let address = base + 0x21000 + 0x10;
        assert!(!is_slot_writable(address, &typical_sections(), base));
    }

    #[test]
    fn slot_in_data_is_writable() {
        let base = 0x1_4000_0000u64;
        let address = base + 0x61000 + 0x100;
        assert!(is_slot_writable(address, &typical_sections(), base));
    }

    #[test]
    fn slot_in_text_is_rejected_even_though_mapped() {
        let base = 0x1_4000_0000u64;
        let address = base + 0x1000 + 0x40;
        assert!(!is_slot_writable(address, &typical_sections(), base), ".text is not a writable pointer slot");
    }

    #[test]
    fn address_below_module_base_or_outside_sections_is_rejected() {
        let base = 0x1_4000_0000u64;
        assert!(!is_slot_writable(base - 1, &typical_sections(), base), "below base");
        // 落在最后一个节区之后（未映射的 RVA）。
        let gap = base + 0x70000;
        assert!(!is_slot_writable(gap, &typical_sections(), base), "outside any section");
    }
}
