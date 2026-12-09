//! 只读 mod zip 归档访问。
//!
//! mod 是普通 zip（`欧卡圣诞节地图.zip`，7429 条目，Stored 507 + Deflate 6922）。
//! 本模块按全名取条目字节：读中央目录建索引，按需 seek 到本地头和压缩数据。
//! 不整包载入（781 MB），不解压未请求的条目。
//!
//! 只读：不改动归档。不识别的结构/损坏的偏移返回 [`ZipError`]，不 panic；
//! 缺条目返回 `None`。

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use flate2::read::DeflateDecoder;

/// 中央目录文件头签名 `PK\x01\x02`。
const CENTRAL_SIG: u32 = 0x0201_4b50;
/// 本地文件头签名 `PK\x03\x04`。
const LOCAL_SIG: u32 = 0x0403_4b50;
/// 中央目录结束记录签名 `PK\x05\x06`。
const EOCD_SIG: u32 = 0x0605_4b50;
/// 单条目声明的解压后上限，防止损坏数据导致巨额分配。
const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

/// zip 读取的结构化错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZipError {
    Io(String),
    NotZip,
    Corrupt(&'static str),
    Unsupported(&'static str),
}

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ZipError::Io(message) => write!(f, "zip IO 错误：{message}"),
            ZipError::NotZip => write!(f, "不是 zip 归档（找不到 EOCD）"),
            ZipError::Corrupt(reason) => write!(f, "zip 结构损坏：{reason}"),
            ZipError::Unsupported(reason) => write!(f, "zip 不受支持：{reason}"),
        }
    }
}

impl std::error::Error for ZipError {}

#[derive(Debug, Clone)]
struct ZipEntry {
    method: u16,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

/// 一个已建立索引的只读 zip（条目元数据在内存，数据按需读取）。
pub struct ZipArchive {
    file: File,
    by_name: HashMap<String, ZipEntry>,
    count: usize,
}

impl ZipArchive {
    /// 打开并解析中央目录；任何不支持的版本/损坏结构返回结构化错误。
    pub fn open(path: &Path) -> Result<Self, ZipError> {
        let mut file = File::open(path).map_err(|e| ZipError::Io(e.to_string()))?;
        let (cd_offset, cd_size, total_entries) = read_eocd(&mut file)?;
        if cd_offset == u32::MAX as u64 || total_entries == u16::MAX as u64 {
            // 本 mod 不是 zip64；遇到就明确不支持而不是猜。
            return Err(ZipError::Unsupported("zip64"));
        }
        file.seek(SeekFrom::Start(cd_offset))
            .map_err(|e| ZipError::Io(e.to_string()))?;
        let mut cd = vec![0u8; cd_size as usize];
        file.read_exact(&mut cd)
            .map_err(|e| ZipError::Io(e.to_string()))?;
        let by_name = parse_central_directory(&cd)?;
        let count = by_name.len();
        Ok(Self {
            file,
            by_name,
            count,
        })
    }

    /// 条目总数（唯一名字计数）。
    pub fn len(&self) -> usize {
        self.count
    }

    /// 是否没有任何条目。
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// 是否存在该全名条目。
    pub fn contains(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    /// 所有条目全名（未排序，视中央目录顺序而定）。
    pub fn entry_names(&self) -> Vec<String> {
        self.by_name.keys().cloned().collect()
    }

    /// 按全名读取并解压条目字节；缺条目返回 `None`。
    pub fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        let entry = self.by_name.get(name)?.clone();
        self.read_entry(&entry).ok()
    }

    /// 读取文本（UTF-8 宽松解码）。
    pub fn read_text(&mut self, name: &str) -> Option<String> {
        let bytes = self.read(name)?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn read_entry(&mut self, entry: &ZipEntry) -> Result<Vec<u8>, ZipError> {
        self.file
            .seek(SeekFrom::Start(entry.local_header_offset))
            .map_err(|e| ZipError::Io(e.to_string()))?;
        let mut header = [0u8; 30];
        self.file
            .read_exact(&mut header)
            .map_err(|e| ZipError::Io(e.to_string()))?;
        let sig = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        if sig != LOCAL_SIG {
            return Err(ZipError::Corrupt("本地头签名不匹配"));
        }
        let name_len = u16::from_le_bytes([header[26], header[27]]) as u64;
        let extra_len = u16::from_le_bytes([header[28], header[29]]) as u64;
        let data_offset = entry.local_header_offset + 30 + name_len + extra_len;
        if entry.compressed_size > MAX_ENTRY_BYTES {
            return Err(ZipError::Corrupt("条目压缩长度超过上限"));
        }
        self.file
            .seek(SeekFrom::Start(data_offset))
            .map_err(|e| ZipError::Io(e.to_string()))?;
        let mut compressed = vec![0u8; entry.compressed_size as usize];
        self.file
            .read_exact(&mut compressed)
            .map_err(|e| ZipError::Io(e.to_string()))?;
        match entry.method {
            0 => {
                // Stored：数据即内容，按声明解压长度截断。
                if compressed.len() as u64 > entry.uncompressed_size {
                    compressed.truncate(entry.uncompressed_size as usize);
                }
                Ok(compressed)
            }
            8 => {
                // Deflate（raw，无 zlib 头）。
                let mut decoder = DeflateDecoder::new(compressed.as_slice());
                let mut data = Vec::with_capacity(entry.uncompressed_size as usize);
                decoder
                    .read_to_end(&mut data)
                    .map_err(|e| ZipError::Io(format!("deflate 解压失败：{e}")))?;
                Ok(data)
            }
            _ => Err(ZipError::Unsupported("压缩方法只支持 Stored/Deflate")),
        }
    }
}

/// 找 EOCD 并返回 (中央目录偏移, 中央目录长度, 条目总数)。
fn read_eocd(file: &mut File) -> Result<(u64, u64, u64), ZipError> {
    let len = file
        .metadata()
        .map_err(|e| ZipError::Io(e.to_string()))?
        .len();
    if len < 22 {
        return Err(ZipError::NotZip);
    }
    let tail_len = len.min(65_557); // 22 + 65535 注释上限
    let tail_start = len - tail_len;
    file.seek(SeekFrom::Start(tail_start))
        .map_err(|e| ZipError::Io(e.to_string()))?;
    let mut tail = vec![0u8; tail_len as usize];
    file.read_exact(&mut tail)
        .map_err(|e| ZipError::Io(e.to_string()))?;

    // 从尾部往前找 EOCD 签名。
    let mut eocd_rel = None;
    let mut i = tail.len().saturating_sub(4);
    loop {
        if u32::from_le_bytes([tail[i], tail[i + 1], tail[i + 2], tail[i + 3]]) == EOCD_SIG {
            eocd_rel = Some(i);
            break;
        }
        if i == 0 {
            break;
        }
        i -= 1;
    }
    let eocd_rel = eocd_rel.ok_or(ZipError::NotZip)?;
    if eocd_rel + 22 > tail.len() {
        return Err(ZipError::Corrupt("EOCD 被截断"));
    }
    let e = &tail[eocd_rel..eocd_rel + 22];
    let total_entries = u16::from_le_bytes([e[10], e[11]]) as u64;
    let cd_size = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as u64;
    let cd_offset = u32::from_le_bytes([e[16], e[17], e[18], e[19]]) as u64;
    Ok((cd_offset, cd_size, total_entries))
}

fn parse_central_directory(cd: &[u8]) -> Result<HashMap<String, ZipEntry>, ZipError> {
    let mut map = HashMap::new();
    let mut cursor = 0usize;
    while cursor + 46 <= cd.len() {
        let sig = u32::from_le_bytes([cd[cursor], cd[cursor + 1], cd[cursor + 2], cd[cursor + 3]]);
        if sig != CENTRAL_SIG {
            return Err(ZipError::Corrupt("中央目录签名不匹配"));
        }
        let method = u16::from_le_bytes([cd[cursor + 10], cd[cursor + 11]]);
        let compressed_size = u32::from_le_bytes([
            cd[cursor + 20],
            cd[cursor + 21],
            cd[cursor + 22],
            cd[cursor + 23],
        ]) as u64;
        let uncompressed_size = u32::from_le_bytes([
            cd[cursor + 24],
            cd[cursor + 25],
            cd[cursor + 26],
            cd[cursor + 27],
        ]) as u64;
        let name_len = u16::from_le_bytes([cd[cursor + 28], cd[cursor + 29]]) as usize;
        let extra_len = u16::from_le_bytes([cd[cursor + 30], cd[cursor + 31]]) as usize;
        let comment_len = u16::from_le_bytes([cd[cursor + 32], cd[cursor + 33]]) as usize;
        let local_header_offset = u32::from_le_bytes([
            cd[cursor + 42],
            cd[cursor + 43],
            cd[cursor + 44],
            cd[cursor + 45],
        ]) as u64;
        let name_start = cursor + 46;
        let name_end = name_start + name_len;
        if name_end > cd.len() {
            return Err(ZipError::Corrupt("中央目录文件名越界"));
        }
        let name = String::from_utf8_lossy(&cd[name_start..name_end]).into_owned();
        map.insert(
            name,
            ZipEntry {
                method,
                compressed_size,
                uncompressed_size,
                local_header_offset,
            },
        );
        cursor = name_end + extra_len + comment_len;
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 可选的圣诞地图 mod zip：由环境变量 `ETS2_TEST_MOD_ZIP` 指定。
    fn mod_zip() -> Option<PathBuf> {
        let path = PathBuf::from(std::env::var_os("ETS2_TEST_MOD_ZIP")?);
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    #[test]
    fn mod_zip_has_7429_entries_and_reads_description() {
        let Some(path) = mod_zip() else {
            eprintln!("skip: mod zip not present");
            return;
        };
        let mut zip = ZipArchive::open(&path).expect("open mod zip");
        assert_eq!(zip.len(), 7429, "mod zip should have 7429 entries");

        let description = zip
            .read_text("description.txt")
            .expect("read description.txt");
        assert_eq!(
            description,
            "缺失/vehicle/car/xmas_winterland/share/shadow_occlusion.tobj",
            "description.txt content mismatch"
        );

        assert!(zip.contains("manifest.sii"), "manifest.sii should exist");
        let manifest = zip.read_text("manifest.sii").expect("read manifest.sii");
        assert!(manifest.contains("package_version"), "{manifest}");
    }

    #[test]
    fn missing_entry_returns_none() {
        let Some(path) = mod_zip() else {
            eprintln!("skip: mod zip not present");
            return;
        };
        let mut zip = ZipArchive::open(&path).expect("open mod zip");
        assert!(zip.read("no/such/entry/at/all.bin").is_none());
        assert!(!zip.contains("no/such/entry/at/all.bin"));
    }

    #[test]
    fn non_zip_is_a_structured_error_not_a_panic() {
        let dir = std::env::temp_dir().join(format!("ets2xp_zip_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("fake.zip");
        std::fs::write(&path, b"this is definitely not a zip file at all").expect("write");
        let error = ZipArchive::open(&path).err().expect("not a zip");
        assert!(matches!(error, ZipError::NotZip), "{error:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
