//! 只读 HashFS v2 归档访问（`*.scs`）。
//!
//! 格式来自 SCS HashFS v2（magic `SCS#`）：
//!
//! * 头部：magic、版本、salt、哈希方法、条目数、条目表/元数据表的压缩长度与
//!   起始偏移；
//! * 条目表：zlib 压缩的定长记录（`u64 hash, u32 metadata_index,
//!   u16 metadata_count, u16 flags`）；
//! * 元数据表：zlib 压缩的字节串，按 `metadata_index * 4` 定位；每个条目先有
//!   `metadata_count` 个 4 字节块描述符（第 4 字节是类型），`Plain`/`Directory`
//!   后面跟 16 字节的 `MainMetadata`；
//! * 文件标识：`CityHash64(UTF-8 path)`（salt 非 0 时路径前拼 salt 的十进制
//!   字符串，本游戏全部归档 salt 为 0）；
//! * 目录列表：目录条目内容是 `u32 count`、`count` 个名字长度、然后名字；以
//!   `/` 开头的名字是子目录。
//!
//! 只读：不改动任何归档。不能识别的版本、损坏的表、越界的偏移都返回
//! [`HashfsError`]，不 panic。
//!
//! 移植自工作区 `tools/hashfs-dump/src/hashfs.rs`，错误类型由字符串改为结构化
//! 枚举，并补了越界长度保护。

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use flate2::read::ZlibDecoder;

use super::cityhash::city_hash64;

/// 头部 magic：`SCS#`（小端 0x23534353）。
const MAGIC: u32 = 0x2353_4353;
/// 支持的 HashFS 版本。
const VERSION_V2: u16 = 2;
/// `MainMetadata` 的类型标记：普通文件。
const CHUNK_PLAIN: u8 = 0x80;
/// `MainMetadata` 的类型标记：目录。
const CHUNK_DIRECTORY: u8 = 0x81;
/// 单条目声明的解压后上限，防止损坏元数据给出荒谬长度导致巨额分配。
const MAX_ENTRY_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// HashFS 读取的结构化错误。任何一条都表示「读不了」，而不是 panic。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashfsError {
    /// 打不开文件或底层 IO 失败。
    Io(String),
    /// magic 不是 `SCS#`。
    NotHashfs,
    /// 版本不是 v2。
    UnsupportedVersion(u16),
    /// 头部/表结构损坏或越界。
    Corrupt(&'static str),
    /// 需要的表为空。
    Empty,
}

impl fmt::Display for HashfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HashfsError::Io(message) => write!(f, "HashFS IO 错误：{message}"),
            HashfsError::NotHashfs => write!(f, "不是 HashFS v2 归档（magic 不匹配）"),
            HashfsError::UnsupportedVersion(version) => {
                write!(f, "不支持的 HashFS 版本 {version}（只支持 v2）")
            }
            HashfsError::Corrupt(reason) => write!(f, "HashFS 结构损坏：{reason}"),
            HashfsError::Empty => write!(f, "HashFS 表为空"),
        }
    }
}

impl std::error::Error for HashfsError {}

/// 一个归档条目的元数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub offset: u64,
    pub size: u32,
    pub compressed_size: u32,
    pub is_compressed: bool,
    pub is_directory: bool,
}

/// 目录列表：子目录名与文件名（相对名字，不含父路径）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirListing {
    pub subdirectories: Vec<String>,
    pub files: Vec<String>,
}

impl DirListing {
    /// 目录是否为空（既无子目录也无文件）。
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.subdirectories.is_empty()
    }
}

/// 一个已解析的 HashFS v2 归档（条目表在内存里，数据按需读取）。
pub struct Archive {
    file: File,
    salt: u16,
    entries: HashMap<u64, Entry>,
}

impl Archive {
    /// 打开并解析归档；任何不支持的头部/损坏的表都返回结构化错误。
    pub fn open(path: &Path) -> Result<Self, HashfsError> {
        let mut file = File::open(path).map_err(|e| HashfsError::Io(e.to_string()))?;
        let (version, salt, entry_table_start, entry_table_len, metadata_start, metadata_len) =
            read_header(&mut file)?;
        if version != VERSION_V2 {
            return Err(HashfsError::UnsupportedVersion(version));
        }
        let entry_table = read_zlib_block(&mut file, entry_table_start, entry_table_len)?;
        let metadata = read_zlib_block(&mut file, metadata_start, metadata_len)?;
        let entries = parse_entries(&entry_table, &metadata)?;
        Ok(Self {
            file,
            salt,
            entries,
        })
    }

    /// 条目总数。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 条目表是否为空。
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 路径的 HashFS 键：去掉开头 `/`，salt 非 0 时前拼它的十进制字符串。
    fn hash_path(&self, path: &str) -> u64 {
        let cleaned = path.trim_start_matches('/');
        if self.salt == 0 {
            city_hash64(cleaned.as_bytes())
        } else {
            let salted = format!("{}{}", self.salt, cleaned);
            city_hash64(salted.as_bytes())
        }
    }

    /// 按路径取条目元数据。
    pub fn entry(&self, path: &str) -> Option<Entry> {
        self.entries.get(&self.hash_path(path)).copied()
    }

    /// 按路径读取并解压文件内容；失败返回结构化错误。
    pub fn try_read(&mut self, path: &str) -> Result<Vec<u8>, HashfsError> {
        let entry = self.entry(path).ok_or(HashfsError::Corrupt("条目不存在"))?;
        self.read_entry(&entry)
    }

    /// 按路径读取文件内容；任何失败都折叠为 `None`（便捷封装）。
    pub fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        self.try_read(path).ok()
    }

    /// 读取一个目录的列表；不是目录或读取失败返回 `None`。
    pub fn list(&mut self, path: &str) -> Option<DirListing> {
        let entry = self.entry(path)?;
        if !entry.is_directory {
            return None;
        }
        let bytes = self.read_entry(&entry).ok()?;
        parse_dir_listing(&bytes).ok()
    }

    fn read_entry(&mut self, entry: &Entry) -> Result<Vec<u8>, HashfsError> {
        let read_len = if entry.is_compressed {
            entry.compressed_size as u64
        } else {
            entry.size as u64
        };
        if read_len > MAX_ENTRY_BYTES {
            return Err(HashfsError::Corrupt("条目长度超过上限"));
        }
        self.file
            .seek(SeekFrom::Start(entry.offset))
            .map_err(|e| HashfsError::Io(e.to_string()))?;
        let mut buffer = vec![0u8; read_len as usize];
        self.file
            .read_exact(&mut buffer)
            .map_err(|e| HashfsError::Io(e.to_string()))?;
        if !entry.is_compressed {
            return Ok(buffer);
        }
        let mut decoder = ZlibDecoder::new(buffer.as_slice());
        let mut data = Vec::with_capacity(entry.size as usize);
        decoder
            .read_to_end(&mut data)
            .map_err(|e| HashfsError::Io(format!("zlib 解压失败：{e}")))?;
        if data.len() > entry.size as usize {
            data.truncate(entry.size as usize);
        }
        Ok(data)
    }

    /// 读取一个已知路径的文本（UTF-8 宽松解码）。
    pub fn read_text(&mut self, path: &str) -> Option<String> {
        let bytes = self.read(path)?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
}

type Header = (u16, u16, u64, u32, u64, u32);

fn read_header(file: &mut File) -> Result<Header, HashfsError> {
    let mut buffer = [0u8; 49];
    file.seek(SeekFrom::Start(0))
        .map_err(|e| HashfsError::Io(e.to_string()))?;
    file.read_exact(&mut buffer)
        .map_err(|e| HashfsError::Io(format!("读取 HashFS 头部失败：{e}")))?;
    let magic = u32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
    if magic != MAGIC {
        return Err(HashfsError::NotHashfs);
    }
    let version = u16::from_le_bytes([buffer[4], buffer[5]]);
    let salt = u16::from_le_bytes([buffer[6], buffer[7]]);
    let entry_table_len = u32::from_le_bytes([buffer[16], buffer[17], buffer[18], buffer[19]]);
    let metadata_len = u32::from_le_bytes([buffer[24], buffer[25], buffer[26], buffer[27]]);
    let entry_table_start = u64::from_le_bytes(buffer[28..36].try_into().unwrap());
    let metadata_start = u64::from_le_bytes(buffer[36..44].try_into().unwrap());
    Ok((
        version,
        salt,
        entry_table_start,
        entry_table_len,
        metadata_start,
        metadata_len,
    ))
}

fn read_zlib_block(file: &mut File, start: u64, len: u32) -> Result<Vec<u8>, HashfsError> {
    if start == 0 || len == 0 {
        return Err(HashfsError::Empty);
    }
    file.seek(SeekFrom::Start(start))
        .map_err(|e| HashfsError::Io(e.to_string()))?;
    let mut compressed = vec![0u8; len as usize];
    file.read_exact(&mut compressed)
        .map_err(|e| HashfsError::Io(e.to_string()))?;
    let mut decoder = ZlibDecoder::new(compressed.as_slice());
    let mut data = Vec::new();
    decoder
        .read_to_end(&mut data)
        .map_err(|e| HashfsError::Io(format!("HashFS 表解压失败：{e}")))?;
    Ok(data)
}

fn parse_entries(entry_table: &[u8], metadata: &[u8]) -> Result<HashMap<u64, Entry>, HashfsError> {
    if !entry_table.len().is_multiple_of(16) {
        return Err(HashfsError::Corrupt("条目表长度不是 16 的倍数"));
    }
    let mut entries = HashMap::with_capacity(entry_table.len() / 16);
    for record in entry_table.as_chunks::<16>().0 {
        let hash = u64::from_le_bytes(record[0..8].try_into().unwrap());
        let metadata_index = u32::from_le_bytes(record[8..12].try_into().unwrap()) as usize;
        let metadata_count = u16::from_le_bytes(record[12..14].try_into().unwrap()) as usize;
        let mut cursor = metadata_index
            .checked_mul(4)
            .ok_or(HashfsError::Corrupt("元数据下标溢出"))?;
        if metadata_count == 0 {
            continue;
        }
        let mut first_type = None;
        for chunk in 0..metadata_count {
            let descriptor = cursor + chunk * 4;
            if descriptor + 4 > metadata.len() {
                return Err(HashfsError::Corrupt("元数据表越界"));
            }
            let chunk_type = metadata[descriptor + 3];
            if first_type.is_none() {
                first_type = Some(chunk_type);
            }
        }
        cursor += metadata_count * 4;
        let Some(chunk_type) = first_type else {
            continue;
        };
        if chunk_type != CHUNK_PLAIN && chunk_type != CHUNK_DIRECTORY {
            // 纹理等打包条目不需要：本地化/def 数据里没有。
            continue;
        }
        if cursor + 16 > metadata.len() {
            return Err(HashfsError::Corrupt("MainMetadata 越界"));
        }
        let main = &metadata[cursor..cursor + 16];
        let compressed_size = u32::from_le_bytes([main[0], main[1], main[2], main[3] & 0x0f]);
        let is_compressed = (main[3] & 0x10) != 0;
        let size = u32::from_le_bytes([main[4], main[5], main[6], main[7] & 0x0f]);
        let offset_block = u32::from_le_bytes([main[12], main[13], main[14], main[15]]);
        let offset = (offset_block as u64) * 16;
        entries.insert(
            hash,
            Entry {
                offset,
                size,
                compressed_size,
                is_compressed,
                is_directory: chunk_type == CHUNK_DIRECTORY,
            },
        );
    }
    Ok(entries)
}

fn parse_dir_listing(bytes: &[u8]) -> Result<DirListing, HashfsError> {
    if bytes.len() < 4 {
        return Err(HashfsError::Corrupt("目录列表太短"));
    }
    let count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let lengths_end = 4 + count;
    if lengths_end > bytes.len() {
        return Err(HashfsError::Corrupt("目录列表名字长度表越界"));
    }
    let lengths = &bytes[4..lengths_end];
    let mut cursor = lengths_end;
    let mut listing = DirListing::default();
    for length in lengths {
        let end = cursor + *length as usize;
        if end > bytes.len() {
            return Err(HashfsError::Corrupt("目录列表名字越界"));
        }
        let name = String::from_utf8_lossy(&bytes[cursor..end]).into_owned();
        cursor = end;
        if let Some(subdirectory) = name.strip_prefix('/') {
            listing.subdirectories.push(subdirectory.to_string());
        } else {
            listing.files.push(name);
        }
    }
    Ok(listing)
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 可选的游戏安装目录：由环境变量 `ETS2_TEST_GAME_DIR` 指定。
    fn game_archive(name: &str) -> Option<PathBuf> {
        let root = PathBuf::from(std::env::var_os("ETS2_TEST_GAME_DIR")?);
        let path = root.join(name);
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    #[test]
    fn parses_a_directory_listing_blob() {
        let mut blob = Vec::new();
        blob.extend_from_slice(&2u32.to_le_bytes());
        blob.push(4);
        blob.push(8);
        blob.extend_from_slice(b"/def");
        blob.extend_from_slice(b"city.sii");
        let listing = parse_dir_listing(&blob).expect("listing parses");
        assert_eq!(listing.subdirectories, vec!["def".to_string()]);
        assert_eq!(listing.files, vec!["city.sii".to_string()]);
    }

    #[test]
    fn truncated_listing_is_an_error_not_a_panic() {
        assert!(parse_dir_listing(&[2, 0, 0, 0, 4]).is_err());
        assert!(parse_dir_listing(&[]).is_err());
    }

    #[test]
    fn zip_files_are_rejected_by_the_magic_check() {
        let dir = std::env::temp_dir().join(format!("ets2xp_hashfs_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("fake.scs");
        let mut bytes = b"PK\x03\x04not a hashfs archive, just a zip file padded to header size".to_vec();
        bytes.resize(64, 0);
        std::fs::write(&path, &bytes).expect("write fake");
        let error = Archive::open(&path).err().expect("zip is not HashFS");
        assert_eq!(error, HashfsError::NotHashfs);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn short_file_is_a_structured_io_error_not_a_panic() {
        let dir = std::env::temp_dir().join(format!("ets2xp_hashfs_short_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("tiny.scs");
        std::fs::write(&path, b"PK").expect("write tiny");
        let error = Archive::open(&path).err().expect("tiny is not HashFS");
        assert!(matches!(error, HashfsError::Io(_)), "{error:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn real_dlc_christmas_lists_def_and_material_and_reads_manifest() {
        let Some(path) = game_archive("dlc_christmas.scs") else {
            eprintln!("skip: dlc_christmas.scs not present");
            return;
        };
        let mut archive = Archive::open(&path).expect("open dlc_christmas.scs");
        assert!(!archive.is_empty(), "entry table should not be empty");
        let root = archive.list("").expect("root listing");
        for expected in ["def", "material", "vehicle", "automat"] {
            assert!(
                root.subdirectories.iter().any(|d| d == expected),
                "root should contain subdir {expected}: {:?}",
                root.subdirectories
            );
        }
        let def = archive.list("def").expect("def listing");
        assert!(!def.is_empty(), "def listing should be non-empty");
        let material = archive.list("material").expect("material listing");
        assert!(!material.is_empty(), "material listing should be non-empty");
        let manifest = archive
            .read_text("dlc_christmas.manifest.sii")
            .expect("read manifest");
        assert!(manifest.contains("eut2_christmas"), "{manifest}");
    }

}
