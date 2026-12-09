# 使用教程

本页面向**使用者**：从零把传送门插件装进 Euro Truck Simulator 2，并在游戏里用起来。
如果你是开发者、想看代码结构或重新构建，请先读 [README](../README.md) 与
[本地资产准备指引](ASSETS.md)。

> **前置条件**：Windows x64、ETS2 **`1.62.3.3`**、能读到游戏安装目录与 mod 目录的写权限。
> 其它版本会安全退出（见第六节），不支持。

---

## 目录

1. [整体流程一览](#一整体流程一览)
2. [第一步：确认游戏版本](#二第一步确认游戏版本)
3. [第二步：准备本地资产](#三第二步准备本地资产)
4. [第三步：构建插件](#四第三步构建插件)
5. [第四步：生成伴随 mod 与插件数据](#五第四步生成伴随-mod-与插件数据)
6. [第五步：安装](#六第五步安装)
7. [第六步：在游戏里验证](#七第六步在游戏里验证)
8. [正常工作时日志长什么样](#八正常工作时日志长什么样)
9. [故障排查](#九故障排查)
10. [卸载](#十卸载)
11. [版本兼容与限制](#十一版本兼容与限制)

---

## 一、整体流程一览

```text
① 确认游戏是 1.62.3.3
        ↓
② 从你本机的 1.57 游戏 + 圣诞地图 mod 提取三份资产（assets/）
        ↓
③ cargo build --release            → 得到 ets2_xmas_portal.dll
        ↓
④ gen_data 生成 data/ ，gen_companion 生成伴随 mod zip
        ↓
⑤ install.ps1 装进游戏目录 + mod 目录
        ↓
⑥ 启动游戏，到传送门旁按触发键
```

第 ②～④ 步是**一次性**的；之后游戏更新前都不必重做。

**为什么需要第 ② 步**：本仓库不附带任何 SCS 游戏资源或第三方 mod 数据（版权原因）。
插件运行需要三份辅助文件，必须从你自己合法持有的游戏文件中提取。完整说明见
[ASSETS.md](ASSETS.md)。

---

## 二、第一步：确认游戏版本

插件只对 `1.62.3.3` 生效。先确认版本，避免白忙：

```powershell
# 看游戏目录里的版本文件（Steam 版）
Get-Content "<游戏目录>\bin\win_x64\eurotrucks2.exe" -TotalCount 0  # 仅确认存在

# 更可靠：看游戏自己写的日志首行
Get-Content "$env:USERPROFILE\Documents\Euro Truck Simulator 2\game.log.txt" -TotalCount 3
```

首行形如：

```text
Euro Truck Simulator 2 init ver.1.62.3.3s (rev. ...)
```

`1.62.3.3` 即可。若是 `1.62.4.x` 或 `1.63.x`，插件会自动判定为不支持并**什么都不写**，
不会改坏游戏——但也帮不上忙。

> `<游戏目录>` 指 Steam 库下的 `steamapps\common\Euro Truck Simulator 2`。
> 下面所有命令里的 `$GameDir` 都指这个路径。

```powershell
$GameDir = "E:\SteamLibrary\steamapps\common\Euro Truck Simulator 2"   # 按你的实际路径改
```

### 怎么找 mod 目录（`$ModDir`）

它**不一定**在 `Documents` 下。ETS2 支持 `-homedir` 启动参数把整个用户目录搬走，
很多玩家（尤其用 mod 管理器或独立存档的）会搬到一个自定义路径。按顺序试：

```powershell
# 1) 默认位置
Test-Path "$env:USERPROFILE\Documents\Euro Truck Simulator 2\mod"

# 2) 如果你用了 -homedir，就看游戏的命令行参数
Get-CimInstance Win32_Process -Filter "Name='eurotrucks2.exe'" |
    Select-Object -ExpandProperty CommandLine

# 3) 直接搜索（慢但可靠）
Get-ChildItem -Path C:\,D:\,E:\ -Directory -Filter "Euro Truck Simulator 2" `
    -Recurse -Depth 4 -ErrorAction SilentlyContinue |
    Where-Object { Test-Path (Join-Path $_.FullName 'mod') } |
    Select-Object -ExpandProperty FullName
```

找到的那个含 `mod\`、`profiles\` 的目录就是游戏用户目录，`$ModDir` 取其下的 `mod`：

```powershell
# 例：用 -homedir 搬到 E 盘时
$ModDir = "E:\Games\ETSATSsave\Euro Truck Simulator 2\mod"
```

> 若 `mod\` 目录不存在，自己建一个即可：`New-Item -ItemType Directory -Force $ModDir`。
> `install.ps1` 在 `-Companion` 模式下要求该目录已存在（否则退出码 4）。

---

## 三、第二步：准备本地资产

完整命令与逐项解释见 [ASSETS.md](ASSETS.md)；这里给可直接执行的版本。

```powershell
# 进入本仓库根目录（Cargo.toml 所在处）
cd <仓库根目录>

# 1) 从你本机的 ETS2 1.57 里取出传送门界面，并自动生成配套声明
cargo run --release --bin extract_asset -- ui "<1.57 游戏目录>\base.scs" assets

# 2) 从你的圣诞地图 mod 生成门配对
cargo run --release --bin extract_asset -- portals "<圣诞地图 mod>.zip" assets
```

成功的输出形如：

```text
wrote assets\ui\portal_teleport.sii
  bytes  = 1411
  sha256 = 178eafcd7293000c06a67bd14849b1e5634e0118e966dce3515e458501c4398e
wrote assets\ui-patch.json
wrote assets\portal-map.json
  pairs = 598
```

得到：

```text
assets\
  ui-patch.json
  portal-map.json
  ui\
    portal_teleport.sii
```

**不要手工编辑这三份文件。** 若你替换了 `.sii`，必须重跑上面的 `ui` 命令让声明与实际
字节重新对齐，否则插件会把数据判为损坏并降级。

> 如果你没有 ETS2 1.57 或那张地图 mod，就无法完成这一步。此时插件仍能加载，但传送
> 界面与门配对不可用（见 [ASSETS.md](ASSETS.md) 第五节）。这是设计内的降级，不是崩溃。

---

## 四、第三步：构建插件

```powershell
cargo build --release
```

产物：

```text
target\release\ets2_xmas_portal.dll
target\release\extract_asset.exe
target\release\gen_data.exe
target\release\gen_companion.exe
```

若第二步做对了，日志里会有：

```text
warning: ets2_xmas_portal@0.1.0: 已嵌入本地资产 3 份，来自 ...\assets
```

没有这行而是 `未发现本地资产目录 …（可选）`，说明资产没就位——回到第二步。

### 生成 DLL 的哈希文件（安装脚本用它做完整性闸门）

```powershell
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\ets2_xmas_portal.dll dist\
(Get-FileHash -Algorithm SHA256 dist\ets2_xmas_portal.dll).Hash.ToLower() `
  + "  ets2_xmas_portal.dll" | Set-Content dist\ets2_xmas_portal.dll.sha256
```

> 同一份源码在不同机器/目录构建，DLL 哈希**不会相同**（内含时间戳与调试路径）。
> 所以每次重建后都要重新生成这个 `.sha256`，否则 `install.ps1` 会以退出码 5 拒绝安装。
> 仓库里不放预编译产物，你必须自己构建。

---

## 五、第四步：生成伴随 mod 与插件数据

### 5.1 插件数据（装进游戏目录）

```powershell
cargo run --release --bin gen_data -- "<圣诞地图 mod>.zip" data --ui assets\ui\portal_teleport.sii
```

产出 `data\portal-map.json` 与 `data\ui-patch.json`。

### 5.2 伴随 mod（装进 mod 目录）

```powershell
cargo run --release --bin gen_companion -- "<圣诞地图 mod>.zip" dist\companion\ets2_xmas_portal_companion.zip
```

产出应恰好 **5 个条目**：

```text
manifest.sii
locale/en_gb/local_module.ets2_xmas_portal.sii
locale/zh_cn/local_module.ets2_xmas_portal.sii
ui/online/portal_teleport.sii
vehicle/car/xmas_winterland/share/shadow_occlusion.tobj
```

### 这两步各自解决什么

| 产物 | 作用 | 不做的后果 |
|---|---|---|
| `data\` | 插件运行时读的门配对与界面声明 | 传送门配对不可用，日志 `event=data_loaded … failed` |
| 伴随 mod | 把 `ui/online/portal_teleport.sii` 交给引擎；**这是引擎肯执行原生传送的前提** | 门旁只有提示文字，按键不传送 |

> 那个 UI 文件是硬前提：实测去掉它之后，门旁只剩本地化提示、按键完全不传送。
> 所以伴随 mod 不能省。

---

## 六、第五步：安装

**先完全退出游戏**（脚本检测到 `eurotrucks2` 进程会拒绝安装，退出码 3）。

### 6.1 先预演（不写任何文件）

```powershell
.\dist\install.ps1 -GameDir $GameDir -ModDir $ModDir -Companion -DryRun
```

### 6.2 正式安装

```powershell
.\dist\install.ps1 -GameDir $GameDir -ModDir $ModDir -Companion
```

### 6.3 脚本做了什么

1. 拒绝在游戏运行时安装；
2. 校验 `dist\ets2_xmas_portal.dll` 与 `.sha256` 一致；
3. 把同名旧 DLL 备份到 `bin\win_x64\plugins\.backup\<时间戳>\`；
4. 复制 DLL → `bin\win_x64\plugins\ets2_xmas_portal.dll`，复制后重算哈希再核对一次；
5. 复制 `data\` → `bin\win_x64\plugins\ets2_xmas_portal\data\`；
6. 复制伴随 mod → `<ModDir>\ets2_xmas_portal_companion.zip`。

装完的目录形状：

```text
<游戏目录>\bin\win_x64\plugins\
  ets2_xmas_portal.dll
  ets2_xmas_portal\
    ets2_xmas_portal.log                    ← 插件日志（运行时生成）
    data\
      portal-map.json
      ui-patch.json
      ui\portal_teleport.sii
```

### 6.4 退出码

| 码 | 含义 | 处理 |
|---|---|---|
| 0 | 成功 | — |
| 2 | 参数错误 / 源文件缺失 | 检查 `GameDir`、`dist\` 内容、是否已在第四步生成伴随 zip |
| 3 | 游戏正在运行 | 完全退出游戏（含后台进程）后重试 |
| 4 | 目标目录不存在 | 核对 `GameDir`、`ModDir` 是否正确 |
| 5 | 哈希不符 | 第三步的 `.sha256` 没重新生成，或 DLL 被改动 |

### 6.5 启用伴随 mod

启动游戏 → **Mod 管理器** → 启用 `ets2_xmas_portal_companion` → 应用更改。
伴随 mod 未启用时，传送不会发生。

---

## 七、第六步：在游戏里验证

1. 启动游戏，载入一个存档；
2. 开车到**传送门**旁（Winterland 与地图上的门）；
3. 门旁出现游戏原生交互提示，文字为「按 E 通过传送门 / Press E to travel through the portal」；
4. 按游戏提示的交互键（通常为 <kbd>E</kbd>，以游戏原生提示为准）；
5. 应发生传送：屏幕进入载入画面后到达目的地，**且不崩溃**。

往返各走一次：从大陆进 Winterland，再从 Winterland 内的返回门出来。

### 判定成功的标志

- 游戏内确实发生了位移（而不是原地不动）；
- 引擎日志 `game.log.txt` 出现 `[actor] Teleported ... to [...]`；
- 引擎日志**没有**出现 `arrays_base_impl.h(583)` 或 `Index outside array boundaries`；
- 游戏进程存活，没有闪退或卡死。

---

## 八、正常工作时日志长什么样

插件日志：

```text
<游戏目录>\bin\win_x64\plugins\ets2_xmas_portal\ets2_xmas_portal.log
```

一次成功启动的关键行（顺序大致如下）：

```text
event=plugin  plugin=ets2_xmas_portal ... dll_dir=<...> expected_game_version=1.62.3.3
event=plugin  game_patch=1.62.3.3 compat=tier1 portal=enabled cargo=enabled result=ok
event=init    ... game_name="Euro Truck Simulator 2 1.62.3.3s" ... compat=tier1 state=initialized result=ok
event=plugin  event=data_dir data_dir=<...>\ets2_xmas_portal\data result=ok
event=plugin  event=data_loaded portal_pairs=598 result=ok
event=patch   target=portal_loading_assert site=0x... result=applied      ← 关键：补丁已打上
event=plugin  event=plugin_wiring game_patch=1.62.3.3 compat=tier1 ... result=ok
```

### 三行容易误读的日志

| 日志 | 是否正常 | 说明 |
|---|---|---|
| `portal=degraded` / `hooks=0` | **正常** | 原生传送走引擎自己的路径，不经插件挂钩。实机验证成功的会话里这两行同样出现，以游戏内是否真的传送为准。 |
| `event=anchor … reason=AnchorUnresolved result=failed` | **正常** | 插件放弃了自建挂钩（fail-closed），改用引擎原生传送 + 补丁路线。 |
| `event=cargo cargo=separated result=separated` | **正常** | 货物能力已分离到独立项目，本插件不装配它；这行只是保持日志字段形状。 |

### 真正需要警惕的行

| 日志 | 含义 | 处理 |
|---|---|---|
| `event=patch … result=signature_mismatch` | 游戏字节与已知指纹不符（版本不对） | 确认是 `1.62.3.3`，见第十一节 |
| `event=patch … result=skipped reason=MainModuleUnknown` | 拿不到主模块基址 | 重启游戏；仍失败请开 issue 附日志 |
| `event=data_load result=failed reason=DataDirMissing` | `data\` 没装到位 | 重跑 `install.ps1`，核对 `plugins\ets2_xmas_portal\data\` |
| `event=assets_embedded result=missing` | 构建时没有本地资产 | 见 [ASSETS.md](ASSETS.md)；插件会降级 |

---

## 九、故障排查

按现象查。

### 9.1 装了但游戏里没有任何反应，门旁也没有提示

1. 确认 DLL 真的被加载：日志里应有 `event=plugin … dll_dir=…`；
2. 没有这行 → DLL 位置不对，或游戏是 32 位/不同 ABI。核对
   `bin\win_x64\plugins\ets2_xmas_portal.dll`（**x64** 目录）；
3. 有这行但 `compat=unsupported` → 版本不是 `1.62.3.3`。

### 9.2 门旁有提示，但按键不传送

这是**伴随 mod 未生效**的典型症状。

1. 游戏 Mod 管理器里确认 `ets2_xmas_portal_companion` 已启用；
2. 核对 zip 里含 `ui/online/portal_teleport.sii`：

   ```powershell
   Add-Type -AssemblyName System.IO.Compression.FileSystem
   $z = [IO.Compression.ZipFile]::OpenRead("$ModDir\ets2_xmas_portal_companion.zip")
   $z.Entries | Select-Object FullName, Length
   $z.Dispose()
   ```

3. 必须看到 `ui/online/portal_teleport.sii`；缺它就先补第四步。

### 9.3 传送了但闪退

1. 查 `game.log.txt` 是否有 `arrays_base_impl.h(583)` / `Index outside`；
2. 有 → 补丁没生效。查插件日志 `event=patch`：
   - `signature_mismatch` → 版本不符；
   - 整行缺失 → `compat` 不是 tier1/tier2，或主模块基址未取到。
3. 没有 → 不是本插件已知的崩溃形态，请附日志开 issue。

### 9.4 安装脚本报退出码 5

```powershell
# 重新生成哈希（第三步 4.1）
(Get-FileHash -Algorithm SHA256 dist\ets2_xmas_portal.dll).Hash.ToLower() `
  + "  ets2_xmas_portal.dll" | Set-Content dist\ets2_xmas_portal.dll.sha256
```

### 9.5 安装脚本报退出码 2 且提到 `companion zip not found`

第四步 5.2 没做。先跑 `gen_companion`，或安装时去掉 `-Companion` 只装插件。

### 9.6 `cargo build` 报 `ui-patch.json` 相关错误

`assets\` 不完整或声明与字节不一致。重跑：

```powershell
cargo run --release --bin extract_asset -- ui "<1.57>\base.scs" assets
```

### 9.7 想确认插件到底加载了哪个版本

```powershell
Get-FileHash -Algorithm SHA256 "$GameDir\bin\win_x64\plugins\ets2_xmas_portal.dll"
Get-Content "$GameDir\bin\win_x64\plugins\ets2_xmas_portal\ets2_xmas_portal.log" -TotalCount 5
```

日志首行会带 `plugin_version=` 与 `dll_dir=`。

---

## 十、卸载

```powershell
# 先看会删什么
.\dist\uninstall.ps1 -GameDir $GameDir -ModDir $ModDir -DryRun

# 正式卸载
.\dist\uninstall.ps1 -GameDir $GameDir -ModDir $ModDir
```

会删除：

- `plugins\ets2_xmas_portal.dll`
- `plugins\ets2_xmas_portal\`（含日志与 `data\`）
- `<ModDir>\ets2_xmas_portal_companion.zip`

**不会**碰：玩家存档、游戏配置、其它插件（`ets2la_plugin.dll`、`scs-telemetry.dll` 等）。

退出码：`0` 成功、`2` 参数错误、`4` 目标目录不存在。

> 卸载时插件会把补丁还原成原始字节（若本会话由它写入）。即使还原失败，游戏进程退出后
> 内存改动本就不保留——补丁不是磁盘修改，**不会**损坏游戏文件。

---

## 十一、版本兼容与限制

### 11.1 只有 1.62.3.3 可用

| 游戏版本 | 分级 | 实际操作 |
|---|---|---|
| `1.62.3.*` | tier1 | 全功能（本教程的路径） |
| `1.60.*` / `1.61.*` | tier2 | 传送名义启用，**未在真机验证** |
| 其它（含 `1.62.4.x`、`1.63.x`、`1.57.x`） | unsupported | 安全退出，只写日志 |

依据见 [CONCLUSION.md](../CONCLUSION.md)。

### 11.2 为什么换版本不能直接改版本号

插件是在 `eurotrucks2.exe` 的固定地址上做 6 字节外科替换：

```text
+0x1012cf1: 0F 83 48 03 00 00   →   E9 B7 FF FF FF 90
（跳过“portal 载入画面空表越界”断言，跳到函数自身的早返回块）
```

写入前逐字节比对指纹，不符就**一个字节都不写**。新版本要重新定位地址与指纹，并重新
做真机验证——不是改个常量就能用。

### 11.3 本插件不做什么

- **不含货物能力**。货物功能在独立项目里，本插件的 `cargo=` 日志恒为 `separated`；
- **不改存档**、不改游戏文件（补丁只在内存）；
- **不联网**、不上传任何数据。

### 11.4 已知误读点

- 日志里 `portal=degraded` 与 `hooks=0` 同时出现，但传送实际可用——以游戏内行为为准；
- `event=anchor … result=failed` 是设计内的 fail-closed，不是故障。

---

## 附 A：本页各步骤的验证状态

为避免误导，逐项说明哪些步骤是真的执行过的、哪些只是文档：

| 步骤 | 验证状态 |
|---|---|
| 第二节 确认版本 | ✅ 在 `1.62.3.3` 实机上读过 `game.log.txt` |
| 第三节 提取资产 | ✅ 从真实 1.57 `base.scs` 提取出 1411 字节界面 + 598 条配对 |
| 第四节 构建 | ✅ 干净副本中 `cargo build --release` 成功，资产被嵌入 |
| 第四节 生成 `.sha256` | ✅ 生成后 `install.ps1` 的哈希闸门接受该文件 |
| 第五节 `gen_data` | ✅ 实跑，产出 144315 字节 / 598 对 |
| 第五节 `gen_companion` | ✅ 实跑，5 条目 / 2606 字节 |
| 第六节 `-DryRun` | ✅ 实跑，退出码 0，路径解析正确 |
| 第六节 正式安装 | ⚠️ **未在本页撰写时执行**（避免改动撰写者的游戏安装）。脚本逻辑与 DryRun 路径已核对，但请以你首次安装的实际输出为准。 |
| 第七节 游戏内传送 | ✅ 由早前的实机验证记录支撑：5 次往返、无越界断言、进程存活。**本页撰写时未重新跑游戏**。 |
| 第八节 日志样例 | ✅ 取自真实运行日志（含 `portal=degraded` 与 `event=patch … applied` 共存的实际形态）。 |
| 第十节 卸载 | ✅ 脚本逻辑与 `-DryRun` 已核对；实际删除操作未在本页撰写时执行。 |

> 撰写本页时的原则：能用命令验证的就真跑一遍，不能跑的就明确标出来，不把“应该如此”
> 写成“已经如此”。

---

## 附 B：一页速查

```powershell
$GameDir = "E:\SteamLibrary\steamapps\common\Euro Truck Simulator 2"
$ModDir  = "<游戏用户目录>\mod"     # 含 profiles\ 的那个目录下的 mod；见第二节
$ModZip  = "<圣诞地图 mod>.zip"

cd <仓库根目录>

# 资产
cargo run --release --bin extract_asset -- ui "<1.57 游戏目录>\base.scs" assets
cargo run --release --bin extract_asset -- portals $ModZip assets

# 构建
cargo build --release

# 哈希
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\ets2_xmas_portal.dll dist\
(Get-FileHash -Algorithm SHA256 dist\ets2_xmas_portal.dll).Hash.ToLower() `
  + "  ets2_xmas_portal.dll" | Set-Content dist\ets2_xmas_portal.dll.sha256

# 生成数据与伴随 mod
cargo run --release --bin gen_data -- $ModZip data --ui assets\ui\portal_teleport.sii
cargo run --release --bin gen_companion -- $ModZip dist\companion\ets2_xmas_portal_companion.zip

# 安装（先退出游戏）
.\dist\install.ps1 -GameDir $GameDir -ModDir $ModDir -Companion -DryRun
.\dist\install.ps1 -GameDir $GameDir -ModDir $ModDir -Companion
```

游戏内：启用伴随 mod → 载入存档 → 到传送门旁 → 按提示键。

验证：`<游戏目录>\bin\win_x64\plugins\ets2_xmas_portal\ets2_xmas_portal.log` 中有
`event=patch … result=applied`，且 `game.log.txt` 有 `[actor] Teleported`、无
`Index outside array boundaries`。