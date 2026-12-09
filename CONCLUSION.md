# 结论：仅 1.62.3.3 验证可用

生成：2026-12-09
适用对象：`ets2_xmas_portal` 插件 + `ets2_xmas_portal_companion` 伴随 mod

---

## 一、结论

**本插件只在 Euro Truck Simulator 2 `1.62.3.3` 上验证可用。其它版本不承诺可用。**

具体地说：

| 能力 | 1.62.3.3 | 其它版本 |
|---|---|---|
| 传送门（原生提示 + 按 Enter 传送） | **可用**，实机验证 5 次往返 | 不保证；补丁指纹不符时自动不生效 |

---

## 二、为什么只有 1.62.3.3

不是「没写多版本代码」，而是**核心机制依赖该版本的精确字节**。

### 2.1 传送靠的是绝对地址 + 字节指纹补丁

`src/portal/code_patch.rs`：

```rust
pub const ASSERT_SITE_RVA: u64 = 0x1012cf1;              // 1.62.3.3 的补丁点
pub const ORIGINAL_BYTES: [u8; 6] = [0x0f,0x83,0x48,0x03,0x00,0x00];  // 该地址的原始字节
pub const PATCHED_BYTES:  [u8; 6] = [0xe9,0xb7,0xff,0xff,0xff,0x90]; // 改成跳过越界断言
```

写入前先读该地址的 6 字节，与 `ORIGINAL_BYTES` 比对：

- 一致 → 写补丁，传送门的载入画面越界断言被跳过，传送可用。
- 不一致 → 返回 `signature_mismatch`，**一个字都不写**，只记日志。

这个设计是安全的（不会把别的版本改坏），但它带来一个直接后果：**在 1.60/1.61 上补丁不生效，而「按 Enter 后崩溃」的根因没被修掉**。

### 2.2 版本分级只到「安全退出」，不是「可用」

`src/boot.rs`：

```rust
if major == 1 && minor == 62 && patch == 3 {
    CompatTier::Tier1          // 全功能
} else if major == 1 && (minor == 60 || minor == 61) {
    CompatTier::Tier2          // 传送名义启用
} else {
    CompatTier::Unsupported    // 安全退出
}
```

单元测试明确断言：

```text
1.62.3.3   → Tier1
1.60.x     → Tier2
1.61.x     → Tier2
1.62.0.10  → Unsupported
1.62.2.1   → Unsupported
1.62.4.0   → Unsupported
1.57.x     → Unsupported
1.63.x     → Unsupported
```

`Tier2` 只是「按约定加载传送模块」，不是「传送已验证可用」。事实上 Tier2 从未在任何真机上跑过一次——本机没有可启动的 1.60/1.61。

### 2.3 需求文档里的「多版本」是纸面承诺

澄清记录原文：

- **D7**：版本范围：多版本兼容，覆盖 1.60/1.61/1.62 系
- **D12**：代码不硬编码版本号，加载时探测版本，不认识的版本安全退出
- **A1**：主目标仍是 1.62.3.3；1.57/1.61 只做探测与安全退出验证，**不做运行验证**（本机无法启动）

交付记录也写了：

> 未验证（无环境）：1.60/1.61 真机运行

即：需求层面写了「多版本」，但落地时只做了 1.62.3.3 这一条真机路径，其它版本只有分级分支和安全退出逻辑。

---

## 三、实测依据

### 3.1 传送（1.62.3.3）

`game.log`（2026-12-08 23:32:55 创建，同一次会话里插件记录 `event=patch ... site=0x7ff7b0152cf1 result=applied`）显示 5 条 `[actor] Teleported` 记录，含多跳 Winterland↔大陆往返，`arrays_base_impl.h(583)` / `Index outside` **零命中**，进程存活（pid 21976）；实测确认「可正常传送、无崩溃、无卡死」。

实测原话：

> transports normally, no crash, no freeze

### 3.2 测试与静态检查

- `cargo test --release`：**147 单测 + 18 集成测试通过，0 失败**
- `cargo clippy --release --all-targets -- -D warnings`：无告警

### 3.3 交付物哈希

| 文件 | 大小 | SHA-256 |
|---|---|---|
| `dist/ets2_xmas_portal.dll` | 378880 | `c8128691ae8758475d783ba50150d92cce217741d91753ba10e3872813ac87d1` |
| `dist/companion/ets2_xmas_portal_companion.zip` | 2695 | `20b233cbee1e579ac0450ffc48c39892b197a550458b3b17a6d5a2ceab8fb19c` |

已安装到游戏目录的 DLL 与本表一致（2026-12-09 核对）。

> 注：DLL 内含构建时间戳与调试目录（RSDS），同一份源码在不同机器或目录重建，哈希不会相同；重建后需同步更新 `.sha256`。

---

## 四、如果要支持其它版本，需要做什么

按工作量从小到大：

1. **为每个目标版本单独定位断言点**：在 Ghidra 里找到该版本 `portal` 载入画面越界断言的对应位置，记录各自的 RVA 与 6 字节指纹，做成「版本 → 补丁点」的表，代码按检测到的版本选表项。
2. **每个版本都要真机验证一次**：补丁打上之后，传送是否真的可用只能靠实测，静态推断不算。
3. **1.57 另说**：它自带 `ui/online/portal_teleport.sii`，走的是另一条路径（不需要伴随 mod 补界面），但 1.57 上是否也有同样的越界断言、是否需要补丁，目前完全没查。

这三项都是独立的取证工作，当前一件都没做。

---

## 五、对使用者的直接含义

- 你在 `1.62.3.3` 上装这套东西，传送能用。
- 游戏一旦更新到 1.62.3.3 以外的版本，插件会**自动失效但不报错**（日志里有 `signature_mismatch`），游戏本身不会被改坏。
- 想在新版本继续用，需要重新做上面的定位取证。

---

## 六、相关文件

```text
src/portal/code_patch.rs   补丁点与指纹常量
src/boot.rs                版本分级逻辑
src/portal/ui.rs           界面字节（编译期嵌入）
data/portal-map.json       从圣诞地图解出的门配对
```