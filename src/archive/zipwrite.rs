//! 确定性的只读 zip 写出器（store 方法，固定时间戳，真实 CRC32）。
//!
//! 用于生成伴随资源包与测试夹具：同一输入两次写出字节完全一致（时间戳固定为 0、
//! 条目按名字排序、store 不压缩），因此「连跑两次哈希相同」。

/// CRC32（IEEE 802.3）查表实现。
fn crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0usize;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

/// 计算一段字节的 CRC32。
pub fn crc32(data: &[u8]) -> u32 {
    let table = crc32_table();
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc = table[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// 用一个只读 zip（store 方法）打包 `entries`（名字 → 字节），返回 zip 字节。
///
/// 条目按名字排序，时间戳与属性固定，保证确定性。
pub fn build_store_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut sorted: Vec<&(String, Vec<u8>)> = entries.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();

    for (name, data) in &sorted {
        let name_bytes = name.as_bytes();
        let offset = out.len() as u32;
        let crc = crc32(data);

        // 本地文件头
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20); // version needed
        push_u16(&mut out, 0); // flags
        push_u16(&mut out, 0); // method = store
        push_u16(&mut out, 0); // mod time (fixed)
        push_u16(&mut out, 0x21); // mod date (fixed 1980-01-01)
        push_u32(&mut out, crc);
        push_u32(&mut out, data.len() as u32); // comp size
        push_u32(&mut out, data.len() as u32); // uncomp size
        push_u16(&mut out, name_bytes.len() as u16);
        push_u16(&mut out, 0); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // 中央目录记录
        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20); // version made by
        push_u16(&mut central, 20); // version needed
        push_u16(&mut central, 0); // flags
        push_u16(&mut central, 0); // method
        push_u16(&mut central, 0); // mod time
        push_u16(&mut central, 0x21); // mod date
        push_u32(&mut central, crc);
        push_u32(&mut central, data.len() as u32);
        push_u32(&mut central, data.len() as u32);
        push_u16(&mut central, name_bytes.len() as u16);
        push_u16(&mut central, 0); // extra
        push_u16(&mut central, 0); // comment
        push_u16(&mut central, 0); // disk start
        push_u16(&mut central, 0); // internal attrs
        push_u32(&mut central, 0); // external attrs
        push_u32(&mut central, offset);
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // 中央目录结束记录
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0); // disk
    push_u16(&mut out, 0); // cd start disk
    push_u16(&mut out, sorted.len() as u16);
    push_u16(&mut out, sorted.len() as u16);
    push_u32(&mut out, cd_size);
    push_u32(&mut out, cd_offset);
    push_u16(&mut out, 0); // comment len

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::ZipArchive;

    #[test]
    fn crc32_matches_known_vector() {
        // "123456789" -> 0xCBF43926（标准 CRC32 测试向量）。
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn build_zip_is_deterministic_and_readable() {
        let entries = vec![
            ("b.txt".to_string(), b"second".to_vec()),
            ("a/inner.txt".to_string(), b"first".to_vec()),
        ];
        let zip1 = build_store_zip(&entries);
        let zip2 = build_store_zip(&entries);
        assert_eq!(zip1, zip2, "two builds must be byte-identical");

        // 用我们自己的 reader 读回内容。
        let dir = std::env::temp_dir().join(format!("ets2xp_zipwrite_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.zip");
        std::fs::write(&path, &zip1).unwrap();
        let mut archive = ZipArchive::open(&path).expect("open built zip");
        assert_eq!(archive.len(), 2);
        assert_eq!(archive.read_text("a/inner.txt").as_deref(), Some("first"));
        assert_eq!(archive.read_text("b.txt").as_deref(), Some("second"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
