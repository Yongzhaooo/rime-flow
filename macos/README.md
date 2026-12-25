# 行云输入法 macOS 版（方案与进度）

**状态：插件已编译，并在隔离目录里用鼠须管 1.1.2 和 nightly 的真实引擎通过上屏回归；还没有装进鼠须管实际使用。** 本页是 macOS 路线的方案和证据入口。

## 结论

macOS 沿用 Windows 的做法：使用官方[鼠须管](https://github.com/rime/squirrel)（Squirrel），不改宿主。行云以混输插件的形式装进 Rime 用户目录（`~/Library/Rime`），包括 Lua 脚本、一个 `librime_mixed_input.dylib`、词表和模型，安装器和 Linux、Windows 共用 `tools/install.py`。

和其他端的差异与复用：

| | Windows | iOS | macOS |
| --- | --- | --- | --- |
| 宿主 | 官方小狼毫 | fcitx5-ios 二次开发 | 官方鼠须管 |
| 插件形态 | `rime_mixed_input.dll`，链接 `rime.dll` 里的 Lua | 静态链接进 App | `librime_mixed_input.dylib`，链接鼠须管 `librime-lua.dylib` 里的 Lua |
| Lua | 5.4 | 5.4（fcitx5-prebuilder） | 5.4.6（1.1.2）、5.4.9（nightly） |
| 安装 | 安装包 + `tools/install.py` | IPA 自签 | `tools/install.py`，以后再做安装包 |
| 语音 | 实验版托盘程序 | 无 | 本阶段不做 |

Rust 核心、Lua 脚本、词表格式、`install.py` 的清单与回滚逻辑都直接复用。只有原生库的链接方式和文件名是 macOS 专有的。`ios/build.py` 在 Mac 上用 fcitx5-prebuilder 的 librime 搭的“宿主引擎”只用于 iOS，不是鼠须管的路径。

## 已核实的事实

2026-12-25 在 macOS 27.2.1（arm64）上核对。下载了官方安装包，只在临时目录解包检查，没有安装。

| 项目 | 鼠须管 1.1.2（2026-01-14 正式版） | nightly（2026-12-22） | 证据 |
| --- | --- | --- | --- |
| 包签名 | Developer ID Installer，已公证 | 同一开发者签名 | `pkgutil --check-signature`、`spctl` |
| 架构 | universal（x86_64 + arm64），最低 macOS 13.0 | 同左 | `lipo`、Info.plist |
| librime | 1.16.0 | 1.19.0 | dylib 版本号 |
| Lua | 5.4.6，静态编进 `Frameworks/rime-plugins/librime-lua.dylib`，导出 `lua_*`/`luaL_*` | 5.4.9，同左 | `strings`、`nm -gU` |
| 签名约束 | hardened runtime；`com.apple.security.cs.disable-library-validation = true`；不在 App 沙盒内 | 同左 | `codesign -d --entitlements` |
| 插件目录 | librime 从自身所在目录的 `rime-plugins/` 加载插件，使用 boost.dll 默认的 `RTLD_LOCAL` | 同左 | librime `plugins/plugins_module.cc`、boost.dll 源码 |

由此得出的影响：

- **整句优选要 librime 1.17 以上。** 1.1.2 自带 1.16.0，会忽略 `translator/max_sentences`，和 Windows 上 0.18.0 之前的小狼毫一样只剩混输和错键修正。nightly 自带 1.19.0，可以用。等鼠须管下一个正式版发布后再定最低版本。
- **外部 dylib 能被 `package.loadlib` 加载。** 鼠须管关闭了库校验，只做 ad-hoc 签名的库也能载入。
- **插件要显式链接到 `@rpath/librime-lua.dylib`。** Lua 符号在 `librime-lua.dylib` 里，而这个库是用 `RTLD_LOCAL` 加载的，所以插件不应依赖平铺命名空间查找（`-undefined dynamic_lookup`）。按 install name 链接后，dyld 会复用已经加载的那份，插件和鼠须管用的就是同一个 Lua。

### 隔离实测（不安装鼠须管）

宿主程序、测试库和用户目录都放在临时目录，用解包出来的两个版本分别测：

| 测试 | 结果 |
| --- | --- |
| C 模块按 `macos/link/librime-lua.tbd` 链接，用到 `src/lua.rs` 的全部 8 个 Lua 函数，arm64 + x86_64 合成 universal | 链接通过，依赖项只有 `@rpath/librime-lua.dylib`，没有 LC_RPATH |
| 真实 librime + librime-lua（Python ctypes 驱动 `eval/revision_rime.py`），`lua_translator` 内用 `package.loadlib` 加载上面的模块 | 两个版本都出候选 `probe8-ok` |
| 模拟鼠须管的签名条件：hardened runtime 宿主带 `disable-library-validation`，加载 ad-hoc 签名的模块 | 通过 |
| 同样条件但去掉 `disable-library-validation` | 拒绝加载（Team ID 不同），说明这条路依赖鼠须管的这项授权 |
| 带下载隔离标记（`com.apple.quarantine`）的 ad-hoc 库 | 被系统拒绝：`library load disallowed by system policy`，并弹出 Gatekeeper 警告 |
| 模块用 `-undefined dynamic_lookup` 链接 | 宿主用 `RTLD_LOCAL` 加载 librime-lua 时找不到符号；在真实 librime 下却能加载，原因未查清，所以不采用 |
| `shutil.copy`、`copy2`、`copyfile` 复制文件 | 都会带上源文件的隔离标记 |

隔离标记那项测试会弹系统警告，以后不再重复。安装器的做法见下文。

### 真实引擎回归（2026-12-25）

用 `macos/build.sh` 编出 universal 库（rustc 1.101.0），依赖项只有 `@rpath/librime-lua.dylib`、`libSystem`、`libiconv`，库内不含构建机路径。万象 18.4.0 按 Windows CI 的方式用 `eval/revision_env.py` 分别部署到 `.work/env/sq-1.1.2` 和 `.work/env/sq-nightly`；万象 LTS 语法模型的上游文件已更换，与锁定的 SHA-256 不符，所以没有使用，和 Windows CI 一样。

| 检查 | 1.1.2（librime 1.16.0） | nightly（librime 1.19.0） |
| --- | --- | --- |
| `eval/check_commit.py`：空格、数字选词、退格、回车、两个开关、记住选择、个人词表增删、整句模型 | 通过 | 通过 |
| 混输首选：`bangwocheckyixia`、`zhegeconfigurationyouwenti`、`yongpythonxiegjiaobenbazhgeapiceyixia` | 帮我 check 一下；这个 configuration 有问题；用 python 写过脚本把这个 API 测一下 | 同左 |
| 纯中文首选：`nihao`、`woxiangqubeijing`、`womenquchifan`、`jintiantianqibucuo`、`xianshiqi`、`zhejianshiqingwomenyaohaohaotaolun`，错键 `jintiantisnqihenhao` | 全部正确，错键修成“今天天气很好” | 同左 |
| 多个整句候选 | 没有：第 2、3 项只是前缀，`max_sentences` 不生效 | 有：如“小名在公园里跑步”，整句优选可用 |
| `macos/install.sh install` → 打字 → `uninstall` → 打字，用户目录为副本 | 安装后 5 条全部正确并提示 1.16.0 缺整句优选；卸载后混输与错键修正消失，`nihao` 等照常，文件与原副本一致（部署产物除外） | 同左，没有版本提示 |

这些在 Python 进程里驱动鼠须管的 librime，走的是同一个插件加载器和同一个 Lua。没有覆盖鼠须管进程自身的签名环境，那部分由前面的 hardened runtime 模拟补充。

### 还没有验证

- 装进 `/Library/Input Methods` 的鼠须管进程里实际加载插件，以及候选窗、失焦、长时间使用和逐键耗时。
- 安装器清除下载隔离标记：只有单元测试（模拟 `xattr`）覆盖，没有用真实隔离文件测试，以免再触发系统警告。
- Intel Mac 和 Rosetta（x86_64 那一半只编译过）。

## 实现

| 文件 | 改动 |
| --- | --- |
| `Cargo.toml` | 新增 feature `squirrel` |
| `build.rs` | macOS 上开启 `squirrel` 时，把 `macos/link/` 加入链接搜索路径 |
| `src/lua.rs` | 开启 `squirrel` 时用 `link(name = "rime-lua")` 声明 Lua 函数；Lua 5.4 的 upvalue 常量沿用非 Linux 分支 |
| `src/lib.rs` | macOS 开启 `squirrel` 时编译 Lua 模块 |
| `macos/link/librime-lua.tbd` | 链接用的符号描述文件：只记录 install name 和 8 个函数，不含鼠须管的二进制 |
| `lua/mixed_split.lua`、`lua/mixed_rank.lua` | 在 Lua 5.4 的候选路径中加入 `librime_mixed_input.dylib` |
| `tools/install.py` | macOS 上安装 `librime_mixed_input.dylib`，安装前检查它导出 `luaopen_rime_mixed_split` 并链接了 `@rpath/librime-lua.dylib`；复制后只清除这个库的下载隔离标记 |
| `macos/build.sh` | 编 arm64 + x86_64 合成 universal 库，去掉构建机路径，检查依赖项 |
| `macos/install.sh` | 包装 `tools/install.py install/uninstall`，默认目录 `~/Library/Rime`，检查鼠须管和 librime 版本，结束后 `Squirrel --reload` |
| `tools/check.sh` | 检查 `macos/*.sh`；在 macOS 上另跑一次 `--features squirrel` 的 clippy |

`squirrel` 默认关闭，所以 macOS 上不加 feature 的 `cargo build` 和 `cargo test` 行为不变。它和 `static-host`（iOS 的 Mac 宿主）不要同时开启。

构建（需要 Rust 和两个 Apple 目标）：

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
macos/build.sh        # 产物在 target/release/librime_mixed_input.dylib
```

只用 `--lib`：`mixed-query` 命令行程序不应链接鼠须管的 Lua。

**下载隔离标记。** 本机编译的库没有这个标记。用户从网上下载的发布包解压后，每个文件都带着它，鼠须管会拒绝加载未公证的库。安装器复制完插件库后会清除这个标记，因为运行安装就代表用户同意使用它。以后如果有开发者签名和公证，可以改为保留标记。

## 语音的边界

本阶段只做键盘混输和就地改词，语音以后单独评估：

- 桌面语音核心是独立进程，前端各端不同。Linux 靠 Fcitx5 的辅助行，Windows 靠托盘程序加 F24 和 DPAPI 交接文件。macOS 要另写一个常驻程序，需要麦克风权限（TCC）、全局按键监听（辅助功能或输入监控权限），还要和鼠须管交接预览，这些都要单独设计和签名。
- `mixed_voice.lua` 的交接文件用 Windows DPAPI 加密，macOS 要改用钥匙串。这属于[数据边界](../docs/architecture.md#数据边界)的改动，需要单独验证。
- macOS 自带听写可以先顶上，正如 iOS 版的说明。

## 按键习惯：Shift 切中英，Caps Lock 打大写

和 Windows、Linux 一样：左右 Shift 单击切换中英文，已经打出的字母按原样上屏；Caps Lock 打开时直接输入大写字母，同时清掉没打完的拼音，关上后回到中文。万象 18.4.0 的 `default.yaml` 已经这样设置，用户目录里的 `default.custom.yaml` 再把这几项写明，以免升级万象后行为改变：

```yaml
patch:
  ascii_composer/good_old_caps_lock: true
  ascii_composer/switch_key/Shift_L: commit_code
  ascii_composer/switch_key/Shift_R: commit_code
  ascii_composer/switch_key/Caps_Lock: clear
```

按鼠须管源码的事件顺序（Caps Lock 只发一次按下，打开时去掉锁定位）在两个版本的引擎上测过，结果符合上面的描述。另外发现 librime 1.19.0 有一处不同：`RimeClearComposition` 之后再按 Shift，会把清掉的字母一起上屏，没装插件的万象也一样，用 Esc 清除则正常；1.16.0 没有这个问题。鼠须管在输入框失焦时会调用这个接口，所以用 nightly 试用时要留意。

macOS 自己也会拦截 Caps Lock：系统设置 → 键盘 → 文字输入 → 输入法“编辑…”里的“使用大写锁定键切换‘ABC’输入法”（`com.apple.HIToolbox` 的 `TISRomanSwitchState`）打开时，单击 Caps Lock 会切输入法而不是打大写。这一项要手动关掉。

## 本机开发环境

`brew install rustup uv shellcheck pulseaudio pkgconf`，然后 `rustup default stable` 和 `rustup target add x86_64-apple-darwin`。`pulseaudio` 和 `pkgconf` 只用于在 macOS 上编译和测试语音核心（`tools/check.sh` 的 Voice core 一步）：缺少 `pkgconf` 时，libpulse 的构建脚本会退回 GNU 链接器才认识的 `-l:` 写法，Apple 链接器会报错。

隔离引擎回归：

```bash
uv run --no-project --with pypinyin==0.55.0 --with psutil python -B tools/bootstrap.py
pkgutil --expand-full Squirrel-1.1.2.pkg .work/macos/pkg   # 只解包，不安装
A=.work/macos/pkg/Payload/Squirrel.app/Contents             # nightly 包多一层 Squirrel-component.pkg
python3 -B eval/revision_env.py --lib $A/Frameworks/librime.1.dylib --shared $A/SharedSupport \
  --src .work/wanxiang-src --out .work/env/sq
python3 -B eval/check_commit.py --lib $A/Frameworks/librime.1.dylib --shared $A/SharedSupport --env .work/env/sq
```

## 下一步

1. 安装鼠须管（需要确认）：会写入 `/Library/Input Methods/Squirrel.app` 并注册输入法。1.1.2 有开发者签名并已公证，但没有整句优选。2026-12-22 的 nightly 带 librime 1.19.0，但只有 ad-hoc 签名，`spctl` 的结果是 rejected，安装包也没有签名。已有日用的 `~/Library/Rime` 时先整份备份。
2. 实机试用：`macos/install.sh install`，在文本编辑里输入 `bangwocheckyixia`，按空格应得到“帮我 check 一下”；再检查 `Ctrl+R` 改词、开关菜单和失焦提交。回滚用 `macos/install.sh uninstall`。
3. 之后再做：免编译的发布包（插件库、Lua、词表和安装脚本，参照 Windows 的 zip），以及 GitHub Actions 的 macOS 构建与引擎检查。
