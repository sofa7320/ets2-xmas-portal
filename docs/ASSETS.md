# 本地资产准备指引

本仓库**不包含**任何 SCS 游戏资源或第三方 mod 数据。插件运行时需要三份辅助资产，
必须由你从自己合法持有的游戏文件中提取。本页给出完整、可执行的提取步骤。

在没有这些资产的情况下，`cargo build` 与 `cargo test` 依然可以正常通过；插件也能
加载，但传送界面与门配对能力会降级（见最后一节）。

---

## 一、需要哪三份资产

| 文件 | 放到哪 | 它是什么 | 从哪来 |
|---|---|---|---|
| `ui/portal_teleport.sii` | `assets/ui/` | 传送门载入画面布局原文（SII 文本） | 你的 ETS2 **1.57** 安装目录里的 `base.scs` |
| `ui-patch.json` | `assets/` | 上面那个文件的声明（字节数 + SHA-256 + 中英提示文本） | 由本仓库的 `extract_asset ui` **自动生成** |
| `portal-map.json` | `assets/` | 地图 mod 里的门店配对（598 对 UID/城市/公司） | 你的圣诞地图 mod 的 `.zip` |

最终目录形状：

```text
assets/
  ui-patch.json
  portal-map.json
  ui/
    portal_teleport.sii
```

`build.rs` 默认读 `<crate 根>/assets/`；也可以用环境变量 `ETS2_ASSET_DIR` 指向别处。

> 为什么是 1.57：1.62 的**全部**归档（含 `dlc_christmas.scs`）都没有
> `ui/online/portal_teleport.sii`——这正是本插件需要伴随 mod 把该界面补回去的原因。
> 1.57 的 `base.scs` 里才有原件。这不是推测，是本仓库 `extract_asset list`
> 在 1.62 全部 122 个 `.scs` 与 1.57 `base.scs` 上逐一核对的结果。

---

## 二、第一步：取出传送门界面

### 2.1 确认文件在哪

```powershell
cargo run --release --bin extract_asset -- list "<1.57 游戏目录>\base.scs" "ui/online"
```

预期在输出里看到：

```text
ui/online/portal_teleport.sii
...
15 match(es) in HashFS archive (0 个目录无法列出)
```

如果 `match(es)` 是 0，说明这个 `base.scs` 不是 1.57 的，或遍历没走通——先换归档再继续，
不要猜路径。

### 2.2 提取并生成声明

```powershell
cargo run --release --bin extract_asset -- ui "<1.57 游戏目录>\base.scs" assets
```

预期输出：

```text
wrote ...\assets\ui\portal_teleport.sii
  bytes  = 1411
  sha256 = 178eafcd7293000c06a67bd14849b1e5634e0118e966dce3515e458501c4398e
wrote ...\assets\ui-patch.json
```

**注意字节数**：直接从归档读出的原件是 **LF 换行、1411 字节**。若你用别的工具
（某些解包器/编辑器）导出，可能得到 CRLF 换行的 1500 字节版本。两者内容等价，
但**字节数不同、SHA-256 也不同**。

插件不关心绝对值，只要求 `ui-patch.json` 的声明与实际字节**自洽**。用本工具生成时
两者一定一致；如果你手工替换了 `.sii`，必须重新生成声明：

```powershell
cargo run --release --bin extract_asset -- ui "<1.57>\base.scs" assets   # 覆盖重生成
```

### 2.3 校验

```powershell
# 声明里的字节数与 SHA-256 必须与实际文件一致
Get-FileHash assets\ui\portal_teleport.sii -Algorithm SHA256
Get-Content assets\ui-patch.json
```

`Get-FileHash` 的小写结果应当等于 `ui-patch.json` 里 `files[0].sha256`，
`(Get-Item ...).Length` 应当等于 `files[0].bytes`。

---

## 三、第二步：生成门配对

```powershell
cargo run --release --bin extract_asset -- portals "<圣诞地图 mod>.zip" assets
```

预期：

```text
wrote ...\assets\portal-map.json
  pairs = 598
```

mod 里必须存在这两个文件，否则会明确报错：

- `def/europe.wotr_portals.sii`
- `def/europe.wotr_company_portals.sii`

不知道名字时先列一遍：

```powershell
cargo run --release --bin extract_asset -- list "<mod>.zip" "wotr"
```

生成是确定性的：同一份 mod 连跑两次，`portal-map.json` 字节完全一致。

---

## 四、第三步：构建与验证

```powershell
cargo build --release
cargo test --release
cargo clippy --release --all-targets -- -D warnings
```

构建日志里应出现：

```text
warning: ets2_xmas_portal@0.1.0: 已嵌入本地资产 3 份，来自 <assets 目录>
```

测试应为 **150 通过、0 失败**。原先依赖真实资产的用例（界面哈希、伴随包生成、
真实 SII 解析等）此时会真正执行；若资产缺失，它们会打印 `skip:` 并跳过而不是失败。

### 生成伴随 mod

```powershell
cargo run --release --bin gen_companion -- "<圣诞地图 mod>.zip" dist\companion\ets2_xmas_portal_companion.zip
```

该命令要求 `assets/ui/portal_teleport.sii` 与 `assets/ui-patch.json` 都存在且自洽，
否则报错并给出缺失项（不会产出残缺包）。

### 生成插件数据

```powershell
cargo run --release --bin gen_data -- "<圣诞地图 mod>.zip" data --ui assets\ui\portal_teleport.sii
```

产出 `data/portal-map.json` 与 `data/ui-patch.json`，装机时随 DLL 一起放进
`bin\win_x64\plugins\ets2_xmas_portal\data\`。

---

## 五、没有资产时会怎样

这是**设计内**的降级，不是崩溃：

| 能力 | 有资产 | 无资产 |
|---|---|---|
| 插件加载 | 正常 | 正常（日志多一行 `event=assets_embedded result=missing`） |
| 传送界面 | 由伴随 mod 或内置回退提供 | `PatchSource::Unavailable`，`lookup` 返回 `None` |
| 门配对 | 从 `portal-map.json` 载入 | 未载入，配对能力不可用 |
| 伴随 mod 生成 | 可生成 | 报错并列出缺失文件 |
| `cargo build` / `cargo test` | 通过 | **同样通过**（相关用例 skip） |

日志里会写：

```text
plugin=ets2_xmas_portal event=assets_embedded result=missing missing=ui/portal_teleport.sii,ui-patch.json,portal-map.json hint=see docs/ASSETS.md
```

---

## 六、合规边界（请先读）

- 这三份文件**不在本仓库，也不在 MIT 许可范围内**。`ui/portal_teleport.sii` 与
  `portal-map.json` 的版权归 SCS Software 与对应 mod 作者所有。
- `extract_asset` 做的是**读取你本机已有的字节**，不下载、不联网、不携带任何第三方内容。
- 请不要把提取出的资产再提交回本仓库或公开分发；仅限你自己在本地使用插件。
- 如果你没有合法持有的 ETS2 1.57 或对应地图 mod，就**无法**完成上述提取——此时插件
  只能以降级状态运行，这是预期行为。

---

## 七、可复现性记录

本文档里的命令与字节数均在工作区实机执行过：

| 项目 | 实测值 |
|---|---|
| 1.57 `base.scs` 内 `ui/online/portal_teleport.sii` | 1411 字节，SHA-256 `178eafcd…c4398e` |
| 圣诞地图 mod 生成的 `portal-map.json` | 598 对，144315 字节，SHA-256 `fe05ca72…53a82e` |
| 1.62 全部归档搜索结果 | `portal_teleport` **0 命中** |
| 资产齐全时 `cargo test --release` | 150 通过，0 失败 |
| 资产缺失时 `cargo test --release` | 150 通过，0 失败（相关用例 skip） |

`portal-map.json` 与仓库历史版本字节完全一致，说明生成逻辑对同一 mod 可复现。