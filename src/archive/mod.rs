//! 归档读取层：只读 SCS 归档与 mod zip。

pub mod cityhash;
pub mod hashfs;
pub mod zipfs;
pub mod zipwrite;

pub use hashfs::{Archive, DirListing, Entry, HashfsError};
pub use zipfs::{ZipArchive, ZipError};
pub use zipwrite::{build_store_zip, crc32};

/// 统一的只读归档访问面：HashFS 与 zip 都按「全名 → 字节」读取。
///
/// 上层（`ui_check`、资源探测、解析器）只依赖这个 trait，不关心底层是 `.scs`
/// 还是 mod 的 `.zip`。
pub trait ArchiveSource {
    /// 按全名读取条目字节；缺条目返回 `None`。
    fn read_bytes(&mut self, path: &str) -> Option<Vec<u8>>;
    /// 是否存在该全名条目。
    fn contains(&self, path: &str) -> bool;
}

impl ArchiveSource for Archive {
    fn read_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
        self.read(path)
    }
    fn contains(&self, path: &str) -> bool {
        self.entry(path).is_some()
    }
}

impl ArchiveSource for ZipArchive {
    fn read_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
        self.read(path)
    }
    fn contains(&self, path: &str) -> bool {
        self.contains(path)
    }
}
