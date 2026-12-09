# ETS2 Xmas Portal

[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)

Euro Truck Simulator 2 圣诞地图（Winterland）**传送门**插件：开车到传送门旁看到游戏原生提示，按 <kbd>E</kbd> 即可在 Winterland 与大陆之间往返，不崩溃、不卡死。

本仓库**只包含传送门能力的代码**，不含任何 SCS 游戏资源或第三方 mod 数据。
运行所需的三份辅助资产需你从自己合法持有的游戏文件中提取，步骤见 **[docs/ASSETS.md](docs/ASSETS.md)**。

**从零开始的使用者请直接看 [docs/USAGE.md](docs/USAGE.md)** —— 那是完整的分步教程（含安装、验证、故障排查、卸载）。

- 验证环境：**Euro Truck Simulator 2 `1.62.3.3`**
- 其它版本：插件会自行判定为不支持并安全退出，不会改坏游戏
- 许可证：代码以 [MIT](LICENSE) 发布；第三方资源不在许可范围内（见第八节）
- 无本地资产时：仍可 `cargo build` / `cargo test`，相关能力自动降级

---

## 一、它做什么

| 能力 | 说明 |
|---|---|
| 原生传送提示 | 传送门旁弹出游戏自己的交互提示，不是自制界面 |
| 按 E 传送 | 走游戏引擎原生传送逻辑，保留过场与载入流程 |
| 消除越界崩溃 | 对 `eurotrucks2.exe` 打 6 字节外科补丁，跳过 portal 载入画面的空表越界断言 |
| 失败即回收 | 版本或字节指纹不符时**一个字节都不写**，只记日志 |

### 崩溃是怎么修掉的

1.62 引擎在「传送成功后加载 `portal` 类型载入画面」时，会到一个按图片类型分槽的
`array_t<Vstring_dyn_t>` 里取第 0 项。离线会话里该槽长度为 0，于是越界断言
`arrays_base_impl.h(583)` 触发，进程直接挂掉。补资源无效——主 mod 已带全套 portal
载入画面，该槽仍然是空的。

插件在初始化时对下面这条分支做外科式替换：

```text
0x141012cf1: 0F 83 48 03 00 00   (JNC 跳断言)   ->   E9 B7 FF FF FF 90  (JMP 到早返回)
```

目标 `0x141012cad` 是函数自身的 `xor eax,eax; ret` 早返回块。写入前先读该处 6 字节，
与已知指纹逐字节比对；不一致就返回 `signature_mismatch`，不写内存、不挂钩。

---

## 二、先准备本地资产

本仓库不带任何 SCS 游戏资源或第三方 mod 数据。**完整步骤见 [docs/ASSETS.md](docs/ASSETS.md)**，
这里只给最短路径：

```powershell
# 1) 从你合法持有的 ETS2 1.57 里取出传送门界面（并生成配套声明）
cargo run --release --bin extract_asset -- ui "<1.57 游戏目录>\base.scs" assets

# 2) 从你的圣诞地图 mod 生成门配对
cargo run --release --bin extract_asset -- portals "<圣诞地图 mod>.zip" assets

# 3) 构建
cargo build --release
```

## 三、安装

需要：Windows x64、已安装的 ETS2 `1.62.3.3`、以及通常的 mod 目录。

```powershell
# 只装插件（DLL + 数据）
.\dist\install.ps1 -GameDir "<游戏安装目录>"

# 同时把伴随 mod 装进 mod 目录
.\dist\install.ps1 `
    -GameDir "<游戏安装目录>" `
    -ModDir  "$env:USERPROFILE\Documents\Euro Truck Simulator 2\mod" `
    -Companion
```

`<游戏安装目录>` 指 ETS2 的安装根目录（Steam 库下 `steamapps\common\Euro Truck
Simulator 2`），脚本会在其下找 `bin\win_x64\plugins`。

先看一眼会做什么、不真写文件：

```powershell
.\dist\install.ps1 -GameDir "<游戏目录>" -Companion -ModDir "<mod 目录>" -DryRun
```

安装脚本的几个硬性行为：

- 游戏正在运行（`eurotrucks2` 进程存在）时**拒绝安装**，退出码 3；
- 复制前备份同名旧 DLL 到 `bin\win_x64\plugins\.backup\<时间戳>\`；
- 复制后重算 SHA-256 与 `ets2_xmas_portal.dll.sha256` 比对，不符退出码 5；
- 只碰自己的文件，其它插件（`ets2la_plugin.dll`、`scs-telemetry.dll` 等）一律不动。

退出码：`0` 成功、`2` 参数错误、`3` 游戏在运行、`4` 目标目录不存在、`5` 哈希不符。

### 卸载

```powershell
.\dist\uninstall.ps1 -GameDir "<游戏目录>" -ModDir "<mod 目录>"
```

会删掉本插件的 DLL、`ets2_xmas_portal\`（含日志与数据）、以及 mod 目录里的
`ets2_xmas_portal_companion.zip`。玩家存档、配置、其它插件不受影响。

---

## 四、目录结构

```text
Cargo.toml                           crate 清单（cdylib + lib）
Cargo.lock                           锁定的依赖版本
build.rs                             可选嵌入本地资产（assets/），缺失则降级
CONCLUSION.md                        版本支持范围的实测结论
LICENSE                              代码的 MIT 许可
.gitignore                           排除 assets/ data/ dist 产物

docs\
  USAGE.md                           从零到跑通的完整使用教程
  ASSETS.md                          三份本地资产的提取指引（必读）

src\
  lib.rs                             SCS SDK 入口：初始化、装配、每帧调度、卸载
  assets.rs                          本地资产的访问面（编译期可选嵌入）
  boot.rs                            版本解析与分级（Tier1 / Tier2 / Unsupported）
  paths.rs                           运行时数据目录定位（从本 DLL 所在目录推出）
  journal.rs                         插件日志（4 MiB 滚动，保留一份 .log.1）
  events.rs / sched.rs               引擎事件与单写者调度
  sii.rs                             SII 文本解析
  data_model.rs / hash_sha256.rs     自带数据模型与 SHA-256
  archive\                           .scs / zip 只读归档与确定性写出
  data\                              离线数据生成（portal-map / ui-patch / 伴随包）
  portal\                            传送门：挂钩、补丁、UI 校验、状态机
  probe\                             版本探测、字节指纹、锚点可信度闸门
  bin\
    extract_asset.rs                 从你本机的 .scs/.zip 提取上述资产
    gen_data.rs                      生成插件自带数据
    gen_companion.rs                 生成伴随 mod 包

dist\
  install.ps1 / uninstall.ps1        安装与卸载

tests\                               集成测试：缺陷条件、保持性、属性、接线
```

**仓库里没有**：`assets/`、`data/`、`dist/*.dll`、`dist/companion/*.zip`。
这些都由你按 [docs/ASSETS.md](docs/ASSETS.md) 从本地合法持有的游戏文件中生成。

---

## 五、从源码构建

需要 Rust 工具链（本仓库以 `rustc 1.100.1` / `cargo 1.100.1` 构建验证）。

```powershell
cargo build --release
# 产物：target\release\ets2_xmas_portal.dll
# 另有 extract_asset.exe / gen_data.exe / gen_companion.exe
```

若 `assets/` 齐全，构建日志会出现 `已嵌入本地资产 3 份`；否则出现
`未发现本地资产目录 …（可选）` 的警告——两种都能构建成功。

发布产物需要生成哈希文件（`install.ps1` 会拿它做完整性闸门）：

```powershell
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\ets2_xmas_portal.dll dist\
(Get-FileHash -Algorithm SHA256 dist\ets2_xmas_portal.dll).Hash.ToLower() `
  + "  ets2_xmas_portal.dll" | Set-Content dist\ets2_xmas_portal.dll.sha256
```

> 注意：DLL 内含构建机时间戳与调试目录（RSDS GUID），因此**同一份源码在不同机器
> 或不同目录构建，哈希不会相同**。所以仓库里不放预编译产物；每次构建后都要重新
> 生成 `.sha256`，否则 `install.ps1` 的哈希闸门会拒绝安装。

### 生成附带数据与伴随包

```powershell
cargo run --release --bin gen_data -- "<圣诞地图 mod>.zip" data --ui assets\ui\portal_teleport.sii
cargo run --release --bin gen_companion -- "<圣诞地图 mod>.zip" dist\companion\ets2_xmas_portal_companion.zip
```

两者都要求 `assets/` 已就位；缺失时**报错并列出缺什么**，不会产出残缺包。
生成器是确定性的：同样的输入连跑两次，输出字节完全一致。

---

## 六、测试

```powershell
cargo test --release
cargo clippy --release --all-targets -- -D warnings
```

当前结果：**150 个单元测试 + 18 个集成测试全部通过，clippy 零告警**。

部分用例依赖本机的游戏文件、mod 与 `assets/` 资产（`eurotrucks2.exe`、`def.scs`、
圣诞地图 zip、传送门界面）。这些不存在时，用例会打印 `skip:` 并直接通过，
而不是伪造结果——所以在纯净环境里跑出的「全绿」并不覆盖那些真机断言。

需要在本地把这些断言真正跑一遍时，环境变量如下（都用绝对路径）：

| 变量 | 指向 |
|---|---|
| `ETS2_ASSET_DIR` | 资产目录（默认 `<crate>/assets`） |
| `ETS2_TEST_GAME_DIR` | 游戏安装根目录（含 `bin\win_x64\eurotrucks2.exe`） |
| `ETS2_TEST_MOD_ZIP` | 圣诞地图 mod 的 `.zip` |
| `ETS2_TEST_DLC_157` | 1.57 的 `dlc_christmas.scs` |
| `ETS2_TEST_SII_PROBE_DIR` | 已解出的 `def_europe.wotr_*.sii` 缓存目录 |
| `ETS2_TEST_UI_TELEPORT_SII` | 单独指定界面字节（覆盖 `assets/` 里的那份） |

---

## 七、版本支持

**只有 `1.62.3.3` 经过真机验证。** 详细依据见 [CONCLUSION.md](CONCLUSION.md)。

| 版本 | 分级 | 传送 |
|---|---|---|
| `1.62.3.*` | Tier1 全功能 | 可用（实机验证 5 次往返） |
| `1.60.*` / `1.61.*` | Tier2 传送名义启用 | **未在真机验证** |
| 其它 | Unsupported | 安全退出，只写日志 |

核心机制依赖该版本的精确字节，所以换版本不是「改个版本号」就能用：需要在
Ghidra 里为新版本重新定位断言点与 6 字节指纹，并重新做真机验证。

---

## 八、已知边界

- **传送门可用，圣诞货物不在此仓库。** 货物那套功能已分离为独立 crate。
- **Tier2 未实测。** `1.60` / `1.61` 只做了分级分支与安全退出，没有任何真机运行记录。
- **日志可能自相矛盾。** 在「原生传送正常工作」的会话里，日志仍可能出现
  `portal=degraded` / `hooks=0`（原生传送并不走插件自己的挂钩路径），看到这两行
  不代表功能失效，以实际游戏内行为为准。
- **补丁按 RVA 定位。** 只对 `eurotrucks2.exe` 的 `1.62.3.3` 版字节生效。

---

## 九、许可证与第三方资源

代码以 [MIT](LICENSE) 发布 © 2026 sofa7320。

### 仓库里没有第三方资源

本仓库**不含**任何 SCS 游戏资源或第三方 mod 数据。下列内容全部由使用者按
[docs/ASSETS.md](docs/ASSETS.md) 在自己机器上生成，不进入版本库
（`.gitignore` 已排除 `assets/`、`data/`、`dist/companion/`、`dist/*.dll`）：

| 内容 | 权利归属 | 使用者如何得到 |
|---|---|---|
| `ui/online/portal_teleport.sii` | SCS Software | 从自己持有的 ETS2 1.57 `base.scs` 提取 |
| `portal-map.json` | 圣诞地图 mod 作者 | 从自己持有的 mod `.zip` 解析 |
| `ets2_xmas_portal.dll` | 含上述界面字节 | 本地 `cargo build` |
| `ets2_xmas_portal_companion.zip` | 含上述界面字节 | 本地 `gen_companion` |

`extract_asset` 只读取你本机已有的文件，不联网、不下载、不携带第三方内容。
**请不要把提取出的资产提交回本仓库或公开分发**；它们不受 MIT 许可覆盖。

若你是权利人并认为本项目的提取方式越界，请开 issue。

本项目与 SCS Software 无隶属关系；`Euro Truck Simulator 2` 及相关资源版权归
SCS Software 所有。使用前请自行确认所在地区与 Steam 订阅条款。