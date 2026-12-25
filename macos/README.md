# 行云输入法 macOS 版（方案与进度）

**状态：方案已定，插件代码骨架已写好，还没有编译和实机验证。** 本页是 macOS 路线的方案和证据入口。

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

### 还没有验证

- 在鼠须管进程里真正加载 Rust 编译的 `librime_mixed_input.dylib`，以及万象方案的部署和打字。上面只证明了同样链接方式的 C 模块可以加载。
- Rust 的 `--features squirrel` 构建本身（本机没有 cargo，还没编译过）。
- 鼠须管的候选窗、失焦、长时间使用和逐键耗时。
- Intel Mac 和 Rosetta。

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

`squirrel` 默认关闭，所以 macOS 上不加 feature 的 `cargo build` 和 `cargo test` 行为不变。它和 `static-host`（iOS 的 Mac 宿主）不要同时开启。

构建（需要 Rust）：

```bash
cargo build --locked --release --lib --features squirrel
# 发布用 universal：
rustup target add x86_64-apple-darwin
cargo build --locked --release --lib --features squirrel --target aarch64-apple-darwin
cargo build --locked --release --lib --features squirrel --target x86_64-apple-darwin
lipo -create target/{aarch64,x86_64}-apple-darwin/release/librime_mixed_input.dylib \
  -output target/release/librime_mixed_input.dylib
```

只用 `--lib`：`mixed-query` 命令行程序不应链接鼠须管的 Lua。

**下载隔离标记。** 本机编译的库没有这个标记。用户从网上下载的发布包解压后，每个文件都带着它，鼠须管会拒绝加载未公证的库。安装器复制完插件库后会清除这个标记，因为运行安装就代表用户同意使用它。以后如果有开发者签名和公证，可以改为保留标记。

## 语音的边界

本阶段只做键盘混输和就地改词，语音以后单独评估：

- 桌面语音核心是独立进程，前端各端不同。Linux 靠 Fcitx5 的辅助行，Windows 靠托盘程序加 F24 和 DPAPI 交接文件。macOS 要另写一个常驻程序，需要麦克风权限（TCC）、全局按键监听（辅助功能或输入监控权限），还要和鼠须管交接预览，这些都要单独设计和签名。
- `mixed_voice.lua` 的交接文件用 Windows DPAPI 加密，macOS 要改用钥匙串。这属于[数据边界](../docs/architecture.md#数据边界)的改动，需要单独验证。
- macOS 自带听写可以先顶上，正如 iOS 版的说明。

## 下一步（每步都需要先确认）

1. 安装 Rust：`brew install rustup`，然后 `rustup default stable`；做 universal 构建时再执行 `rustup target add x86_64-apple-darwin`。另装 `brew install uv shellcheck` 来跑 `tools/check.sh`（actionlint 和 Python 依赖由 uv 临时提供）。
2. 编译 `--features squirrel`，用 `otool -L` 确认依赖项只有 `@rpath/librime-lua.dylib` 和系统库。
3. **不装鼠须管的隔离引擎测试**：在 `.work/macos/` 解包鼠须管，生成 `private/` 词表，用 `eval/env.py` 部署万象副本，再运行 `python3 -B eval/check_commit.py --lib <解包目录>/Squirrel.app/Contents/Frameworks/librime.1.dylib --shared <解包目录>/Squirrel.app/Contents/SharedSupport --env .work/env/stock`。1.1.2 和 nightly 各跑一次，同时对比混输和纯中文。
4. 安装鼠须管：这会写入 `/Library/Input Methods/Squirrel.app` 并注册输入法。机器上已有日用的 `~/Library/Rime` 时，先整份备份，再决定在哪个目录试用。
5. 实机试用：`python3 -B tools/install.py install ~/Library/Rime`，然后 `"/Library/Input Methods/Squirrel.app/Contents/MacOS/Squirrel" --reload`，在文本编辑里输入 `bangwocheckyixia`。回滚用 `tools/install.py uninstall` 再重新部署。
