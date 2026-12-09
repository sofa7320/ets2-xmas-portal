# ETS2 Xmas Portal

[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)

Euro Truck Simulator 2 圣诞地图（Winterland）**传送门**插件：开车到传送门旁看到游戏原生提示，按 <kbd>E</kbd> 即可在 Winterland 与大陆之间往返，不崩溃、不卡死。

本仓库**只包含传送门能力**。圣诞货物（Cargo）那套功能已经拆成独立 crate，不在这个仓库里。

- 验证环境：**Euro Truck Simulator 2 `1.62.3.3`**
- 其它版本：插件会自行判定为不支持并安全退出，不会改坏游戏
- 许可证：[MIT](LICENSE)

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

## 二、安装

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

## 三、目录结构

```text
Cargo.toml                           crate 清单（cdylib + lib）
Cargo.lock                           锁定的依赖版本
CONCLUSION.md                        版本支持范围的实测结论
LICENSE                              MIT

src\
  lib.rs                             SCS SDK 入口：初始化、装配、每帧调度、卸载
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
    gen_data.rs                      生成插件自带数据
    gen_companion.rs                 生成伴随 mod 包

data\
  portal-map.json                    从圣诞地图解出的门配对（598 对）
  ui-patch.json                      传送门界面声明（长度 + SHA-256 + 双语文本）
  ui\portal_teleport.sii             1.57 原版界面（1500 字节，编译期嵌入）

dist\
  ets2_xmas_portal.dll               已构建产物（378880 字节）
  ets2_xmas_portal.dll.sha256        产物哈希
  install.ps1 / uninstall.ps1        安装与卸载
  companion\ets2_xmas_portal_companion.zip   伴随 mod（5 条目）

tests\                               集成测试：缺陷条件、保持性、属性、接线
```

---

## 四、从源码构建

需要 Rust 工具链（本仓库以 `rustc 1.100.1` / `cargo 1.100.1` 构建验证）。

```powershell
cargo build --release
# 产物：target\release\ets2_xmas_portal.dll；另有 gen_data.exe / gen_companion.exe
```

发布产物需要重新生成哈希文件：

```powershell
(Get-FileHash -Algorithm SHA256 target\release\ets2_xmas_portal.dll).Hash.ToLower() `
  + "  ets2_xmas_portal.dll" | Set-Content dist\ets2_xmas_portal.dll.sha256
```

> 注意：DLL 内含构建机时间戳与调试目录（RSDS GUID），因此**同一份源码在不同机器
> 或不同目录构建，哈希不会相同**。本仓库 `dist\` 里的产物与其 `.sha256` 成对，
> 你自己重建后请同步更新 `.sha256`，否则 `install.ps1` 的哈希闸门会拒绝安装。

### 重新生成自带数据

```powershell
cargo run --release --bin gen_data -- <圣诞地图.zip> data --ui data\ui\portal_teleport.sii
cargo run --release --bin gen_companion -- <圣诞地图.zip> dist\companion\ets2_xmas_portal_companion.zip
```

生成器是确定性的：同样的输入连跑两次，输出字节完全一致。

---

## 五、测试

```powershell
cargo test --release
cargo clippy --release --all-targets -- -D warnings
```

当前结果：**147 个单元测试 + 18 个集成测试全部通过，clippy 零告警**。

部分用例依赖本机的游戏文件与 mod（`eurotrucks2.exe`、`def.scs`、圣诞地图 zip）。
这些文件不存在时，用例会打印 `skip:` 并直接通过，而不是伪造结果——所以在纯净
环境里跑出的「全绿」并不覆盖那些真机断言。

---

## 六、版本支持

**只有 `1.62.3.3` 经过真机验证。** 详细依据见 [CONCLUSION.md](CONCLUSION.md)。

| 版本 | 分级 | 传送 |
|---|---|---|
| `1.62.3.*` | Tier1 全功能 | 可用（实机验证 5 次往返） |
| `1.60.*` / `1.61.*` | Tier2 传送名义启用 | **未在真机验证** |
| 其它 | Unsupported | 安全退出，只写日志 |

核心机制依赖该版本的精确字节，所以换版本不是「改个版本号」就能用：需要在
Ghidra 里为新版本重新定位断言点与 6 字节指纹，并重新做真机验证。

---

## 七、已知边界

- **传送门可用，圣诞货物不在此仓库。** 货物那套功能已分离为独立 crate。
- **Tier2 未实测。** `1.60` / `1.61` 只做了分级分支与安全退出，没有任何真机运行记录。
- **日志可能自相矛盾。** 在「原生传送正常工作」的会话里，日志仍可能出现
  `portal=degraded` / `hooks=0`（原生传送并不走插件自己的挂钩路径），看到这两行
  不代表功能失效，以实际游戏内行为为准。
- **补丁按 RVA 定位。** 只对 `eurotrucks2.exe` 的 `1.62.3.3` 版字节生效。

---

## 八、许可证与第三方资源

代码以 [MIT](LICENSE) 发布 © 2026 sofa7320。

**仓库内的第三方资源不在 MIT 覆盖范围内，请不要以 MIT 条款再分发它们：**

| 文件 | 来源 | 说明 |
|---|---|---|
| `data/ui/portal_teleport.sii` | SCS `1.57` 的 `dlc_christmas.scs` | SCS 的 UI 布局原文（1500 B），为让引擎生成原生传送界面而原样嵌入 |
| `dist/ets2_xmas_portal.dll` | 同上（编译期嵌入） | 二进制内含上述 1500 B 原文 |
| `dist/companion/ets2_xmas_portal_companion.zip` | 同上 | 内含 `ui/online/portal_teleport.sii` |
| `data/portal-map.json` | 第三方圣诞地图 mod 的 `def/europe.wotr_*.sii` | 解出的 598 条门配对（UID 与城市/公司名） |

这些资源是为互操作性（让游戏引擎识别自家界面与地图数据）而随附的衍生/引用内容，
版权归各自权利人所有。若你是权利人并希望移除，请开 issue。

本项目与 SCS Software 无隶属关系；`Euro Truck Simulator 2` 及相关资源版权归
SCS Software 所有。使用前请自行确认所在地区与 Steam 订阅条款。