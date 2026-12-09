//! 外科式补丁：跳过 `FUN_141012c90` 的越界断言，让「portal 载入画面为空」
//! 退化为「无图」而不是崩溃（情形 A'）。
//!
//! # 为什么需要
//!
//! 1.62 引擎在「传送成功后加载 portal 类型载入画面」时，会到某个按图片类型分槽的
//! `array_t<Vstring_dyn_t>` 取第 0 项；该槽在离线会话里长度为 0 → 越界断言
//! `arrays_base_impl.h(583)` → 崩溃。补资源无效（主 mod 已带全套 portal 载入画面仍空表）。
//! 唯一既保住「引擎自己传送」又消除崩溃的做法，是把这条断言分支改成早返回。
//!
//! # 补丁内容（见 `research/fix-axis-assert-skip.md`）
//!
//! ```text
//! 0x141012cf1: 0F 83 48 03 00 00   (JNC assert)  ->  E9 B7 FF FF FF 90  (JMP early-ret)
//! ```
//! 目标 `0x141012cad` 是函数自身的 `xor eax,eax; ...; ret` 早返回块。
//!
//! # 安全边界
//!
//! * 只在「基址 + RVA 处的 6 个原字节 == 已知指纹」时才写（版本/签名不符 → 不写、记日志）；
//! * 通过 [`CodePatcher`] 抽象写内存，测试用内存表验证；Windows 实现用 `VirtualProtect`；
//! * 幂等：已是补丁字节则不重复写；卸载时写回原字节。

use crate::PLUGIN_NAME;

/// 断言分支 RVA（`0x141012cf1 - 0x140000000`）。
pub const ASSERT_SITE_RVA: u64 = 0x1012cf1;
/// 早返回块 RVA（`0x141012cad - 0x140000000`）。
pub const EARLY_RET_RVA: u64 = 0x1012cad;
/// 补丁前原始字节（JNC 到 assert 块）。
pub const ORIGINAL_BYTES: [u8; 6] = [0x0f, 0x83, 0x48, 0x03, 0x00, 0x00];
/// 补丁后字节（JMP 到早返回 + 1 字节 NOP）。
pub const PATCHED_BYTES: [u8; 6] = [0xe9, 0xb7, 0xff, 0xff, 0xff, 0x90];

/// 补丁结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchOutcome {
    /// 本次写入成功。
    Applied,
    /// 已是补丁字节，无需再写（幂等）。
    AlreadyPatched,
    /// 现场字节与已知指纹不符（版本/签名不符），未写。
    SignatureMismatch,
    /// 写内存失败。
    WriteFailed,
}

impl PatchOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            PatchOutcome::Applied => "applied",
            PatchOutcome::AlreadyPatched => "already_patched",
            PatchOutcome::SignatureMismatch => "signature_mismatch",
            PatchOutcome::WriteFailed => "write_failed",
        }
    }

    /// 是否处于「补丁已就位」（本次写入或原本就在）。
    pub fn is_effective(self) -> bool {
        matches!(self, PatchOutcome::Applied | PatchOutcome::AlreadyPatched)
    }
}

/// 按地址读写原始字节（测试用内存表；Windows 用 `VirtualProtect`）。
pub trait CodePatcher {
    /// 读 `len` 字节；不可读返回 `None`。
    fn read(&self, address: u64, len: usize) -> Option<Vec<u8>>;
    /// 写字节并返回是否成功。
    fn write(&mut self, address: u64, bytes: &[u8]) -> bool;
}

/// 计算补丁目标地址（`base + RVA`）。
pub fn patch_site(base: u64) -> u64 {
    base.wrapping_add(ASSERT_SITE_RVA)
}

/// 对指定模块基址做「跳过断言」补丁。
///
/// * `base`：`eurotrucks2.exe` 在内存中的基址；
/// * `patcher`：字节读写后端。
///
/// 只有现场字节等于 [`ORIGINAL_BYTES`] 才写；等于 [`PATCHED_BYTES`] 视为已补丁。
pub fn apply_skip_assert(base: u64, patcher: &mut dyn CodePatcher) -> PatchOutcome {
    let site = patch_site(base);
    let current = match patcher.read(site, ORIGINAL_BYTES.len()) {
        Some(bytes) => bytes,
        None => return PatchOutcome::SignatureMismatch,
    };
    if current == ORIGINAL_BYTES {
        if patcher.write(site, &PATCHED_BYTES) {
            PatchOutcome::Applied
        } else {
            PatchOutcome::WriteFailed
        }
    } else if current == PATCHED_BYTES {
        PatchOutcome::AlreadyPatched
    } else {
        PatchOutcome::SignatureMismatch
    }
}

/// 卸载：把补丁字节写回原字节（仅在当前是补丁字节时）。
pub fn remove_skip_assert(base: u64, patcher: &mut dyn CodePatcher) -> PatchOutcome {
    let site = patch_site(base);
    match patcher.read(site, PATCHED_BYTES.len()) {
        Some(bytes) if bytes == PATCHED_BYTES => {
            if patcher.write(site, &ORIGINAL_BYTES) {
                PatchOutcome::Applied
            } else {
                PatchOutcome::WriteFailed
            }
        }
        Some(bytes) if bytes == ORIGINAL_BYTES => PatchOutcome::AlreadyPatched,
        _ => PatchOutcome::SignatureMismatch,
    }
}

/// 供 `event=patch` 日志用的明细。
pub fn patch_log_detail(outcome: PatchOutcome, base: u64) -> String {
    format!(
        "plugin={} event=patch target=portal_loading_assert site=0x{:x} result={}",
        PLUGIN_NAME,
        patch_site(base),
        outcome.as_str()
    )
}

/// Windows 进程内字节读写：用 `VirtualProtect` 临时改为 `PAGE_EXECUTE_READWRITE`，
/// 写完恢复原保护。非 Windows 平台恒失败（fail-closed，不臆造写入能力）。
pub struct InProcessCode;

#[cfg(windows)]
mod win_impl {
    use super::{CodePatcher, InProcessCode};
    use windows::Win32::Foundation::FALSE;
    use windows::Win32::System::Memory::{
        VirtualProtect, PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS,
    };

    impl CodePatcher for InProcessCode {
        fn read(&self, address: u64, len: usize) -> Option<Vec<u8>> {
            // SAFETY: 调用方保证 address 是本进程内 eurotrucks2.exe 的 .text 地址，
            // 区间可读；越界读只会失败，不会 UB（由调用方指纹校验兜底）。
            let slice = unsafe { std::slice::from_raw_parts(address as *const u8, len) };
            Some(slice.to_vec())
        }

        fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
            let mut old = PAGE_PROTECTION_FLAGS(0);
            // SAFETY: 同上；先把该页改成可写可执行，写入后恢复。
            let ok = unsafe {
                VirtualProtect(
                    address as *const core::ffi::c_void,
                    bytes.len(),
                    PAGE_EXECUTE_READWRITE,
                    &mut old,
                )
            };
            if ok == FALSE {
                return false;
            }
            // SAFETY: 已改为可写；bytes 长度与目标区间一致。
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len());
            }
            let mut restored = PAGE_PROTECTION_FLAGS(0);
            unsafe {
                let _ = VirtualProtect(
                    address as *const core::ffi::c_void,
                    bytes.len(),
                    old,
                    &mut restored,
                );
            }
            true
        }
    }
}

#[cfg(not(windows))]
impl CodePatcher for InProcessCode {
    fn read(&self, _address: u64, _len: usize) -> Option<Vec<u8>> {
        None
    }
    fn write(&mut self, _address: u64, _bytes: &[u8]) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// 内存字节后端：按地址存单字节。
    struct MemPatcher {
        bytes: HashMap<u64, u8>,
        writable: bool,
    }
    impl MemPatcher {
        fn with(base: u64, initial: &[u8], writable: bool) -> Self {
            let mut bytes = HashMap::new();
            for (i, &b) in initial.iter().enumerate() {
                bytes.insert(patch_site(base) + i as u64, b);
            }
            Self { bytes, writable }
        }
    }
    impl CodePatcher for MemPatcher {
        fn read(&self, address: u64, len: usize) -> Option<Vec<u8>> {
            (0..len as u64).map(|i| self.bytes.get(&(address + i)).copied()).collect()
        }
        fn write(&mut self, address: u64, data: &[u8]) -> bool {
            if !self.writable {
                return false;
            }
            for (i, &b) in data.iter().enumerate() {
                self.bytes.insert(address + i as u64, b);
            }
            true
        }
    }

    const BASE: u64 = 0x1_4000_0000;

    #[test]
    fn applies_patch_when_original_signature_matches() {
        let mut p = MemPatcher::with(BASE, &ORIGINAL_BYTES, true);
        let outcome = apply_skip_assert(BASE, &mut p);
        assert_eq!(outcome, PatchOutcome::Applied);
        assert!(outcome.is_effective());
        assert_eq!(p.read(patch_site(BASE), 6).unwrap(), PATCHED_BYTES.to_vec());
        assert!(patch_log_detail(outcome, BASE).contains("result=applied"));
    }

    #[test]
    fn is_idempotent_when_already_patched() {
        let mut p = MemPatcher::with(BASE, &ORIGINAL_BYTES, true);
        assert_eq!(apply_skip_assert(BASE, &mut p), PatchOutcome::Applied);
        assert_eq!(apply_skip_assert(BASE, &mut p), PatchOutcome::AlreadyPatched);
    }

    #[test]
    fn refuses_to_patch_on_signature_mismatch() {
        // 现场字节不是已知原字节 → 不写。
        let wrong = [0x90, 0x90, 0x90, 0x90, 0x90, 0x90];
        let mut p = MemPatcher::with(BASE, &wrong, true);
        let outcome = apply_skip_assert(BASE, &mut p);
        assert_eq!(outcome, PatchOutcome::SignatureMismatch);
        assert!(!outcome.is_effective());
        assert_eq!(p.read(patch_site(BASE), 6).unwrap(), wrong.to_vec(), "must not write");
    }

    #[test]
    fn write_failure_is_reported() {
        let mut p = MemPatcher::with(BASE, &ORIGINAL_BYTES, false);
        assert_eq!(apply_skip_assert(BASE, &mut p), PatchOutcome::WriteFailed);
    }

    #[test]
    fn unreadable_site_is_signature_mismatch_not_panic() {
        struct Empty;
        impl CodePatcher for Empty {
            fn read(&self, _a: u64, _l: usize) -> Option<Vec<u8>> {
                None
            }
            fn write(&mut self, _a: u64, _b: &[u8]) -> bool {
                false
            }
        }
        assert_eq!(apply_skip_assert(BASE, &mut Empty), PatchOutcome::SignatureMismatch);
    }

    #[test]
    fn remove_restores_original_bytes() {
        let mut p = MemPatcher::with(BASE, &ORIGINAL_BYTES, true);
        apply_skip_assert(BASE, &mut p);
        let outcome = remove_skip_assert(BASE, &mut p);
        assert_eq!(outcome, PatchOutcome::Applied);
        assert_eq!(p.read(patch_site(BASE), 6).unwrap(), ORIGINAL_BYTES.to_vec());
    }

    #[test]
    fn patched_bytes_encode_jump_to_early_return() {
        // 校验补丁的 rel32 指向 EARLY_RET_RVA（自洽性，防手抄错）。
        let rel = i32::from_le_bytes([
            PATCHED_BYTES[1],
            PATCHED_BYTES[2],
            PATCHED_BYTES[3],
            PATCHED_BYTES[4],
        ]);
        let from_next = ASSERT_SITE_RVA as i64 + 5;
        let target = from_next + rel as i64;
        assert_eq!(target, EARLY_RET_RVA as i64, "rel32 must land on early-return block");
        assert_eq!(PATCHED_BYTES[0], 0xe9);
        assert_eq!(PATCHED_BYTES[5], 0x90);
    }
}
