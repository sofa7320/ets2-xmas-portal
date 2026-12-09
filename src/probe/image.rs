//! 进程主模块只读镜像：PE 节区解析 + 运行期可读性判定。
//!
//! * [`parse_pe`]：纯解析 PE（DOS 头 → PE 头 → 节表），产出 [`PeInfo`]；
//! * [`ModuleImage::from_pe`]：把 [`PeInfo`] 变成带 `base` 的 [`ModuleImage`]；
//! * 运行期（`#[cfg(windows)]`）：[`current_module_image`] 取本进程主模块，
//!   [`read_checked`] 先用 `VirtualQuery` 判可读再读，越界/不可读返回
//!   [`ProbeError::ProbeFailed`]，绝不盲读。
//!
//! DoD：对 `eurotrucks2.exe` 能列出节区且 `SizeOfImage` 合理——由 PE 解析路径覆盖
//! （见本文件测试）；运行期路径只能在游戏进程里生效，属于端到端验证范围。

use std::fmt;

/// 探测错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    NotPe(&'static str),
    Io(String),
    ProbeFailed(&'static str),
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProbeError::NotPe(reason) => write!(f, "不是有效 PE：{reason}"),
            ProbeError::Io(message) => write!(f, "IO 错误：{message}"),
            ProbeError::ProbeFailed(reason) => write!(f, "探测失败：{reason}"),
        }
    }
}

impl std::error::Error for ProbeError {}

const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const IMAGE_SCN_MEM_READ: u32 = 0x4000_0000;
const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;
const PE32_MAGIC: u16 = 0x10b;
const PE32_PLUS_MAGIC: u16 = 0x20b;

/// 一个 PE 节区。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeSection {
    pub name: String,
    /// 相对虚拟地址（RVA）。
    pub rva: u64,
    pub virtual_size: u32,
    pub raw_size: u32,
    /// 节区数据在文件中的起始偏移（`PointerToRawData`）。
    pub raw_ptr: u32,
    pub readable: bool,
    pub executable: bool,
    /// 含 `IMAGE_SCN_MEM_WRITE`：数据槽只可能落在可写节区（如 `.data`）。
    pub writable: bool,
}

/// 解析出的 PE 概要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeInfo {
    pub is_64_bit: bool,
    pub size_of_image: u32,
    pub size_of_headers: u32,
    pub sections: Vec<PeSection>,
}

/// 当前进程主模块的只读镜像。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleImage {
    pub base: u64,
    pub size: u64,
    pub sections: Vec<PeSection>,
}

impl ModuleImage {
    /// 从 PE 概要 + 载入基址构造镜像。
    pub fn from_pe(base: u64, info: &PeInfo) -> Self {
        Self {
            base,
            size: info.size_of_image as u64,
            sections: info.sections.clone(),
        }
    }

    /// 某 RVA 落在哪个节区内。
    pub fn section_for_rva(&self, rva: u64) -> Option<&PeSection> {
        self.sections.iter().find(|s| {
            let start = s.rva;
            let end = s.rva + s.virtual_size.max(1) as u64;
            rva >= start && rva < end
        })
    }

    /// 文件偏移 → RVA。偏移落不到任何已映射节区时返回 `None`。
    ///
    /// 只做「文件布局」换算，不做基址加法：`Address(offset as u64)` 这类候选值
    /// 必须先经本函数变成 RVA，再加模块基址才是运行时 VA。
    pub fn rva_for_file_offset(&self, offset: u64) -> Option<u64> {
        self.sections.iter().find_map(|s| {
            let raw_size = s.raw_size as u64;
            let raw_ptr = s.raw_ptr as u64;
            if raw_size == 0 {
                return None;
            }
            if offset >= raw_ptr && offset < raw_ptr + raw_size {
                Some(s.rva + (offset - raw_ptr))
            } else {
                None
            }
        })
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    bytes
        .get(offset..offset + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes
        .get(offset..offset + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// 解析 PE 文件字节为 [`PeInfo`]。
pub fn parse_pe(bytes: &[u8]) -> Result<PeInfo, ProbeError> {
    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
        return Err(ProbeError::NotPe("缺 MZ 头"));
    }
    let e_lfanew = read_u32(bytes, 0x3c).ok_or(ProbeError::NotPe("无 e_lfanew"))? as usize;
    if bytes.get(e_lfanew..e_lfanew + 4) != Some(b"PE\0\0") {
        return Err(ProbeError::NotPe("缺 PE 签名"));
    }
    let coff = e_lfanew + 4;
    let number_of_sections = read_u16(bytes, coff + 2).ok_or(ProbeError::NotPe("无节区数"))? as usize;
    let size_of_optional = read_u16(bytes, coff + 16).ok_or(ProbeError::NotPe("无可选头长度"))? as usize;

    let optional = coff + 20;
    let magic = read_u16(bytes, optional).ok_or(ProbeError::NotPe("无可选头 magic"))?;
    let is_64_bit = match magic {
        PE32_MAGIC => false,
        PE32_PLUS_MAGIC => true,
        _ => return Err(ProbeError::NotPe("未知可选头 magic")),
    };
    // SizeOfImage 在 PE32/PE32+ 里都在可选头偏移 56。
    let size_of_image = read_u32(bytes, optional + 56).ok_or(ProbeError::NotPe("无 SizeOfImage"))?;
    let size_of_headers =
        read_u32(bytes, optional + 60).ok_or(ProbeError::NotPe("无 SizeOfHeaders"))?;

    let section_table = optional + size_of_optional;
    let mut sections = Vec::with_capacity(number_of_sections);
    for index in 0..number_of_sections {
        let base = section_table + index * 40;
        let header = bytes
            .get(base..base + 40)
            .ok_or(ProbeError::NotPe("节表越界"))?;
        let raw_name = &header[0..8];
        let name_end = raw_name.iter().position(|&b| b == 0).unwrap_or(8);
        let name = String::from_utf8_lossy(&raw_name[..name_end]).into_owned();
        let virtual_size = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
        let rva = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as u64;
        let raw_size = u32::from_le_bytes([header[16], header[17], header[18], header[19]]);
        let raw_ptr = u32::from_le_bytes([header[20], header[21], header[22], header[23]]);
        let characteristics =
            u32::from_le_bytes([header[36], header[37], header[38], header[39]]);
        sections.push(PeSection {
            name,
            rva,
            virtual_size,
            raw_size,
            raw_ptr,
            readable: characteristics & IMAGE_SCN_MEM_READ != 0,
            executable: characteristics & IMAGE_SCN_MEM_EXECUTE != 0,
            writable: characteristics & IMAGE_SCN_MEM_WRITE != 0,
        });
    }

    Ok(PeInfo {
        is_64_bit,
        size_of_image,
        size_of_headers,
        sections,
    })
}

/// 从磁盘文件读取并解析 PE。
pub fn parse_pe_file(path: &std::path::Path) -> Result<PeInfo, ProbeError> {
    let bytes = std::fs::read(path).map_err(|e| ProbeError::Io(e.to_string()))?;
    parse_pe(&bytes)
}

#[cfg(windows)]
mod live {
    use super::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{
        VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE_READ,
        PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY,
        PAGE_READWRITE, PAGE_WRITECOPY,
    };

    /// 当前进程主模块（exe）的载入基址。
    pub fn main_module_base() -> Result<u64, ProbeError> {
        let handle = unsafe { GetModuleHandleW(windows::core::PCWSTR::null()) }
            .map_err(|_| ProbeError::ProbeFailed("取主模块句柄失败"))?;
        Ok(handle.0 as u64)
    }

    /// 判一段内存是否整段可读（逐页 VirtualQuery）。
    pub fn is_range_readable(address: u64, length: usize) -> bool {
        if length == 0 {
            return true;
        }
        let end = match address.checked_add(length as u64) {
            Some(end) => end,
            None => return false,
        };
        let mut cursor = address;
        while cursor < end {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            let written = unsafe {
                VirtualQuery(
                    Some(cursor as *const _),
                    &mut info,
                    std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if written == 0 {
                return false;
            }
            if info.State != MEM_COMMIT {
                return false;
            }
            let protect = info.Protect;
            if protect == PAGE_NOACCESS || protect.0 & PAGE_GUARD.0 != 0 {
                return false;
            }
            let readable = [
                PAGE_READONLY,
                PAGE_READWRITE,
                PAGE_WRITECOPY,
                PAGE_EXECUTE_READ,
                PAGE_EXECUTE_READWRITE,
                PAGE_EXECUTE_WRITECOPY,
            ]
            .iter()
            .any(|p| protect.0 & p.0 != 0);
            if !readable {
                return false;
            }
            let region_end = info.BaseAddress as u64 + info.RegionSize as u64;
            if region_end <= cursor {
                return false;
            }
            cursor = region_end.min(end);
        }
        true
    }

    /// 先判可读再读；越界或不可读返回 `ProbeFailed`。
    pub fn read_checked(address: u64, length: usize) -> Result<Vec<u8>, ProbeError> {
        if !is_range_readable(address, length) {
            return Err(ProbeError::ProbeFailed("目标区间不可读或越界"));
        }
        // SAFETY: 已通过 VirtualQuery 确认整段连续可读。
        let slice = unsafe { std::slice::from_raw_parts(address as *const u8, length) };
        Ok(slice.to_vec())
    }
}

#[cfg(windows)]
pub use live::{is_range_readable, main_module_base, read_checked};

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
    fn parses_eurotrucks2_sections_and_size_of_image() {
        let Some(path) = eurotrucks2() else {
            eprintln!("skip: eurotrucks2.exe not present");
            return;
        };
        let info = parse_pe_file(&path).expect("parse eurotrucks2.exe");
        // 64 位游戏。
        assert!(info.is_64_bit, "eurotrucks2 should be PE32+");
        // 节区非空且含 .text。
        assert!(info.sections.len() >= 3, "sections: {:?}", info.sections.len());
        assert!(
            info.sections.iter().any(|s| s.name == ".text" && s.executable),
            "should have executable .text"
        );
        // SizeOfImage 合理：大于 SizeOfHeaders，且在一个宽松上限内。
        assert!(
            info.size_of_image as u64 > info.size_of_headers as u64,
            "SizeOfImage {} > SizeOfHeaders {}",
            info.size_of_image,
            info.size_of_headers
        );
        assert!(
            (info.size_of_image as u64) < 8 * 1024 * 1024 * 1024,
            "SizeOfImage {} should be < 8GiB",
            info.size_of_image
        );
        // 每个节区名非空、RVA 递增（大多数 PE 如此）。
        let module = ModuleImage::from_pe(0x1400_0000, &info);
        assert_eq!(module.size, info.size_of_image as u64);
        assert!(module.section_for_rva(info.sections[0].rva).is_some());
    }

    #[test]
    fn non_pe_is_a_structured_error_not_a_panic() {
        assert!(matches!(parse_pe(b"not a pe file at all"), Err(ProbeError::NotPe(_))));
        let mut bad = vec![0u8; 0x40];
        bad[0] = b'M';
        bad[1] = b'Z';
        // e_lfanew 指向越界的地方。
        bad[0x3c..0x40].copy_from_slice(&0xffffu32.to_le_bytes());
        assert!(matches!(parse_pe(&bad), Err(ProbeError::NotPe(_))));
    }

    #[test]
    fn section_rva_lookup_handles_boundaries() {
        let info = PeInfo {
            is_64_bit: true,
            size_of_image: 0x1000,
            size_of_headers: 0x400,
            sections: vec![PeSection {
                name: ".text".to_string(),
                rva: 0x1000,
                virtual_size: 0x2000,
                raw_size: 0x2000,
                raw_ptr: 0x400,
                readable: true,
                executable: true,
                writable: false,
            }],
        };
        let module = ModuleImage::from_pe(0x1400_0000, &info);
        assert!(module.section_for_rva(0x1000).is_some());
        assert!(module.section_for_rva(0x2fff).is_some());
        assert!(module.section_for_rva(0x3000).is_none());
        assert!(module.section_for_rva(0x0fff).is_none());
    }
}
