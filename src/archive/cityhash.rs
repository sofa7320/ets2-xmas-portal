//! CityHash64（Google CityHash 参考实现里的 64 位变体）。
//!
//! SCS 的 HashFS v2 用 `CityHash64(UTF-8 path)` 作为文件标识，所以按已知路径读取
//! 文件必须能算出同一个哈希。实现逐段对照参考实现，测试用固定期望值钉住。
//!
//! 移植自工作区 `tools/hashfs-dump/src/cityhash.rs`（只读取证工具），进入插件库
//! 后供 `archive::hashfs` 使用。

/// CityHash 的 k0。
const K0: u64 = 0xc3a5_c85c_97cb_3127;
/// CityHash 的 k1。
const K1: u64 = 0xb492_b66f_be98_f273;
/// CityHash 的 k2。
const K2: u64 = 0x9ae1_6a3b_2f90_404f;
/// CityHash 的 k3。
const K3: u64 = 0xc949_d7c7_509e_6557;
/// `Hash128to64` 的乘数。
const K_MUL: u64 = 0x9ddf_ea08_eb38_2d69;

fn rot(val: u64, shift: u32) -> u64 {
    val.rotate_right(shift)
}

fn shift_mix(val: u64) -> u64 {
    val ^ (val >> 47)
}

fn fetch32(data: &[u8], pos: usize) -> u64 {
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&data[pos..pos + 4]);
    u32::from_le_bytes(bytes) as u64
}

fn fetch64(data: &[u8], pos: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&data[pos..pos + 8]);
    u64::from_le_bytes(bytes)
}

/// `Hash128to64`：把 128 位输入折成 64 位（CityHash 的内部混合）。
fn hash_len_16(u: u64, v: u64) -> u64 {
    let mut a = (u ^ v).wrapping_mul(K_MUL);
    a ^= a >> 47;
    let mut b = (v ^ a).wrapping_mul(K_MUL);
    b ^= b >> 47;
    b.wrapping_mul(K_MUL)
}

/// 0..=16 字节（CityHash64 的 `HashLen0to16`）。
fn hash_len_0_to_16(data: &[u8], len: usize) -> u64 {
    if len > 8 {
        let a = fetch64(data, 0);
        let b = fetch64(data, len - 8);
        return hash_len_16(a, rot(b.wrapping_add(len as u64), len as u32)) ^ b;
    }
    if len >= 4 {
        let a = fetch32(data, 0);
        return hash_len_16(
            (len as u64).wrapping_add(a << 3),
            fetch32(data, len - 4),
        );
    }
    if len > 0 {
        let a = data[0] as u64;
        let b = data[len >> 1] as u64;
        let c = data[len - 1] as u64;
        let y = a.wrapping_add(b << 8);
        let z = (len as u64).wrapping_add(c << 2);
        return shift_mix(y.wrapping_mul(K2) ^ z.wrapping_mul(K3)).wrapping_mul(K2);
    }
    K2
}

/// 17..=32 字节。
fn hash_len_17_to_32(data: &[u8], len: usize) -> u64 {
    let a = fetch64(data, 0).wrapping_mul(K1);
    let b = fetch64(data, 8);
    let c = fetch64(data, len - 8).wrapping_mul(K2);
    let d = fetch64(data, len - 16).wrapping_mul(K0);
    hash_len_16(
        rot(a.wrapping_sub(b), 43)
            .wrapping_add(rot(c, 30))
            .wrapping_add(d),
        a.wrapping_add(rot(b ^ K3, 20))
            .wrapping_sub(c)
            .wrapping_add(len as u64),
    )
}

/// 33..=64 字节。
fn hash_len_33_to_64(data: &[u8], len: usize) -> u64 {
    let mut z = fetch64(data, 24);
    let mut a = fetch64(data, 0)
        .wrapping_add((len as u64).wrapping_add(fetch64(data, len - 16)).wrapping_mul(K0));
    let mut b = rot(a.wrapping_add(z), 52);
    let mut c = rot(a, 37);
    a = a.wrapping_add(fetch64(data, 8));
    c = c.wrapping_add(rot(a, 7));
    a = a.wrapping_add(fetch64(data, 16));
    let vf = a.wrapping_add(z);
    let vs = b.wrapping_add(rot(a, 31)).wrapping_add(c);

    a = fetch64(data, 16).wrapping_add(fetch64(data, len - 32));
    z = fetch64(data, len - 8);
    b = rot(a.wrapping_add(z), 52);
    c = rot(a, 37);
    a = a.wrapping_add(fetch64(data, len - 24));
    c = c.wrapping_add(rot(a, 7));
    a = a.wrapping_add(fetch64(data, len - 16));
    let wf = a.wrapping_add(z);
    let ws = b.wrapping_add(rot(a, 31)).wrapping_add(c);

    let mixed = shift_mix(
        vf.wrapping_add(ws)
            .wrapping_mul(K2)
            .wrapping_add(wf.wrapping_add(vs).wrapping_mul(K0)),
    );
    shift_mix(mixed.wrapping_mul(K0).wrapping_add(vs)).wrapping_mul(K2)
}

/// `WeakHashLen32WithSeeds`：返回 (first, second)。
fn weak_hash_len_32_with_seeds(
    w: u64,
    x: u64,
    y: u64,
    z: u64,
    mut a: u64,
    mut b: u64,
) -> (u64, u64) {
    a = a.wrapping_add(w);
    b = rot(b.wrapping_add(a).wrapping_add(z), 21);
    let c = a;
    a = a.wrapping_add(x);
    a = a.wrapping_add(y);
    b = b.wrapping_add(rot(a, 44));
    (a.wrapping_add(z), b.wrapping_add(c))
}

fn weak_hash_len_32_with_seeds_at(data: &[u8], pos: usize, a: u64, b: u64) -> (u64, u64) {
    weak_hash_len_32_with_seeds(
        fetch64(data, pos),
        fetch64(data, pos + 8),
        fetch64(data, pos + 16),
        fetch64(data, pos + 24),
        a,
        b,
    )
}

/// CityHash64；`data` 是路径的 UTF-8 字节（不含结尾 NUL）。
pub fn city_hash64(data: &[u8]) -> u64 {
    let len = data.len();
    if len <= 16 {
        return hash_len_0_to_16(data, len);
    }
    if len <= 32 {
        return hash_len_17_to_32(data, len);
    }
    if len <= 64 {
        return hash_len_33_to_64(data, len);
    }

    let mut x = fetch64(data, len - 40);
    let mut y = fetch64(data, len - 16).wrapping_add(fetch64(data, len - 56));
    let mut z = hash_len_16(
        fetch64(data, len - 48).wrapping_add(len as u64),
        fetch64(data, len - 24),
    );
    let mut v = weak_hash_len_32_with_seeds_at(data, len - 64, len as u64, z);
    let mut w = weak_hash_len_32_with_seeds_at(data, len - 32, y.wrapping_add(K1), x);
    x = x.wrapping_mul(K1).wrapping_add(fetch64(data, 0));

    let mut offset = 0usize;
    let mut remaining = (len - 1) & !63usize;
    loop {
        x = rot(
            x.wrapping_add(y)
                .wrapping_add(v.0)
                .wrapping_add(fetch64(data, offset + 8)),
            37,
        )
        .wrapping_mul(K1);
        y = rot(
            y.wrapping_add(v.1)
                .wrapping_add(fetch64(data, offset + 48)),
            42,
        )
        .wrapping_mul(K1);
        x ^= w.1;
        y = y.wrapping_add(v.0).wrapping_add(fetch64(data, offset + 40));
        z = rot(z.wrapping_add(w.0), 33).wrapping_mul(K1);
        v = weak_hash_len_32_with_seeds_at(data, offset, v.1.wrapping_mul(K1), x.wrapping_add(w.0));
        w = weak_hash_len_32_with_seeds_at(
            data,
            offset + 32,
            z.wrapping_add(w.1),
            y.wrapping_add(fetch64(data, offset + 16)),
        );
        std::mem::swap(&mut z, &mut x);
        offset += 64;
        remaining -= 64;
        if remaining == 0 {
            break;
        }
    }

    hash_len_16(
        hash_len_16(v.0, w.0)
            .wrapping_add(shift_mix(y).wrapping_mul(K1))
            .wrapping_add(z),
        hash_len_16(v.1, w.1).wrapping_add(x),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 期望值由 TruckLib 0.2.7（MIT）的 `CityHash.CityHash64` 生成，与 Google
    /// CityHash 参考实现一致；空串等于 k2 常量，是额外自检。
    #[test]
    fn matches_pinned_cityhash64_vectors() {
        let vectors: &[(&str, u64)] = &[
            ("", 0x9ae1_6a3b_2f90_404f),
            ("a", 0x2420_662c_d003_acfa),
            ("abc", 0x3a91_2f48_3a4e_ce31),
            ("locale", 0x8d93_23ef_8acf_7b46),
            ("locale/zh_cn", 0x8347_1918_63c8_94c1),
            ("def/city", 0x5e1b_1d2c_9282_70d1),
            ("def/cargo", 0xc7c6_9ea2_a311_c39d),
            ("company.volatile.tree_et.felixstowe", 0xe65b_dfc0_a664_6544),
            ("0123456789abcdef", 0x099d_21e9_9dac_3317),
            ("0123456789abcdefghijklmnopqrstuvwxyz", 0xbbdb_4b73_ac4b_6f28),
        ];
        for (text, expected) in vectors {
            let actual = city_hash64(text.as_bytes());
            assert_eq!(
                actual, *expected,
                "CityHash64({text:?}) = 0x{actual:016x}, expected 0x{expected:016x}"
            );
        }
    }

    #[test]
    fn long_inputs_use_the_loop_and_stay_stable() {
        let long = "def/city/".repeat(20);
        let first = city_hash64(long.as_bytes());
        assert_eq!(city_hash64(long.as_bytes()), first);
        assert_ne!(first, city_hash64("def/city/".as_bytes()));
    }
}
