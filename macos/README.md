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
| 语音 | 实验版托盘程序 | 无 | 开发中：Rime 内触发 + 独立语音 App，见[语音](#语音) |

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
| `macos/install.sh` | 包装 `tools/install.py install/uninstall`，默认目录 `~/Library/Rime`，检查鼠须管和 librime 版本，结束后 `Squirrel --quit` 让系统重启鼠须管：librime-lua 一个进程只有一个 Lua 环境，`require` 过的模块不随重新部署更新 |
| `tools/check.sh` | 检查 `macos/*.sh`；在 macOS 上另跑一次 `--features squirrel` 的 clippy |

`squirrel` 默认关闭，所以 macOS 上不加 feature 的 `cargo build` 和 `cargo test` 行为不变。它和 `static-host`（iOS 的 Mac 宿主）不要同时开启。

构建（需要 Rust 和两个 Apple 目标）：

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
macos/build.sh        # 产物在 target/release/librime_mixed_input.dylib
```

只用 `--lib`：`mixed-query` 命令行程序不应链接鼠须管的 Lua。

**下载隔离标记。** 本机编译的库没有这个标记。用户从网上下载的发布包解压后，每个文件都带着它，鼠须管会拒绝加载未公证的库。安装器复制完插件库后会清除这个标记，因为运行安装就代表用户同意使用它。以后如果有开发者签名和公证，可以改为保留标记。

## 语音

目标是和 Windows、Linux 的交互一致：按住右 Option 说话，松开出整句候选，空格或回车上屏，左右方向键逐词移动，上下键或数字换词，退格删词，Esc 恢复或取消。

### 触发键和物理按键

触发键是 Rime 的 `Alt_R`，也就是系统眼里的右 Option（`kVK_RightOption`）。鼠须管在 `flagsChanged` 里把 Shift、Control、Option、Command 的按下和松开都交给 Rime：右 Option 是 `Alt_R`，右 Command 是 `Super_R`（[`SquirrelInputController.swift`](https://github.com/rime/squirrel/blob/master/sources/SquirrelInputController.swift)、`MacOSKeyCodes.swift`），所以两个键单独按下都能被 Lua 看到。这里只接管 `Alt_R`，`Super_R` 留给应用的快捷键。

键位对调发生在 HID 层，早于鼠须管。在“系统设置 → 键盘 → 键盘快捷键 → 修饰键”里把 Option 和 Command 对调后，`defaults -currentHost read -g` 里的 `com.apple.keyboard.modifiermapping.*` 会出现 `30064771303 → 30064771302`（右 Command 0xE7 → 右 Option 0xE6）。这时按住**物理右 Command** 就会触发语音，物理右 Option 则变成 Command。这个设置按键盘分别保存，换外接键盘要单独看。`macos/voice.sh install` 结束时运行 `macos/trigger_key.py` 读这份设置，右 Option 被改过时直接说明该按哪个物理键，没改过则不提示。


```
鼠须管进程                                   行云语音.app（launchd 启动）
  librime → lua/mixed_voice.lua               rime-flow-voice-macos（voice/macos）
            └ librime_mixed_input.dylib ──socket──┤  session.rs、rime.rs（与 Windows 共用）
                                                   └ rime-flow-voice 核心（voice/core，子进程）
                                                        └ AudioToolbox 录音、X-ASR 识别
```

- **触发键由 Rime 看到。** 鼠须管把右 Option 的按下和松开都交给 Rime，Lua 处理器接住后转给代理。不需要全局键盘钩子、辅助功能或输入监控权限。只在鼠须管是当前输入法时可用，这一点和 Fcitx5 版相同。
- **上屏是输入法自己的上屏。** 代理回复的视图和 Windows 交给小狼毫的是同一种格式（`rime::format`），`mixed_voice.lua` 照原样画在鼠须管的候选框里，确认后由鼠须管上屏。不合成按键。
- **失焦和密码框。** 输入上下文消失时插件发 `focus`，代理丢弃会话，不留文字。macOS 在安全输入框里会停用第三方输入法，所以密码框里不会触发。
- **为什么要单独的 App。** macOS 的麦克风授权记在“负责的 App”名下。鼠须管没有声明 `NSMicrophoneUsageDescription`，它拉起的子进程录音会被拒绝（按系统规则推断，未实测）。所以代理放在自己的 `.app` 里（`voice/macos/Info.plist`），由 launchd 启动，第一次录音时系统弹窗询问一次。
- **socket。** `~/Library/Application Support/rime-flow/voice/agent.sock`，目录 0700、socket 0600，接受连接前用 `getpeereid` 核对是同一用户；已有代理在运行时第二个拒绝启动。请求一行一个：`key NAME 1|0` 或 `focus`；回答 `pass` 或一个视图块。文字只在内存里，不像 Windows 那样经过加密文件。
- **按下时的提示。** 按下后代理最多等 150 ms 让麦克风打开，打开了就显示“正在听…”。没打开（第一次使用时系统正在询问权限）就显示“正在打开麦克风…”：Rime 只在有按键时重画，这一屏会一直保留到松开，所以按下那一刻必须给出提示，否则看起来像没反应。
- **实时预览暂不做。** Rime 只在有按键时刷新界面，按住期间显示“正在听…”，松开后直接出整句。要边说边出字，需要代理自己画一个不抢焦点的预览窗，作为第二阶段。

### 和其他端共用的部分

| 部分 | macOS 的做法 |
| --- | --- |
| 识别、尾音、清洗、专名、逐词替换、热词、诊断日志（`voice/core`） | 原样复用，核心只把录音换成 AudioToolbox（`src/mic.rs`），不再依赖 PulseAudio |
| 会话逻辑和按键语义（`voice/windows/src/session.rs`） | 原文件用 `#[path]` 引入，不复制 |
| 交给 Rime 的视图格式（`voice/windows/src/rime.rs` 的 `format`） | 同上 |
| 候选框里的绘制（`lua/mixed_voice.lua`） | 复用解析和绘制，只换读取方式（下一步） |
| 词表 | 读 `~/Library/Rime` 的 `mixed-input/terms.tsv` 等，规则同[语音说明](../voice/README.md#词库) |
| 加密保存录音（实验模式） | 同一份 `keep.rs` 和 `vault.rs`，密钥放登录钥匙串（经 `/usr/bin/security`，密钥走标准输入，重签 App 不触发钥匙串授权）。`macos/voice.sh install --keep` 打开，默认关闭 |

### 实测：X-ASR 480 ms 在 Apple M5 上（2026-12-25）

模型由 `voice/fetch_model.sh` 下载到 `~/Library/Application Support/rime-flow/voice-model`（下载 127 MB，解压后 162 MB，SHA-256 与脚本一致）。音频是 macOS `say -v Tingting` 合成的 16 kHz 公开句子：20 条短句（1.4–3.9 秒）和 3 条长句（11.7–14.6 秒），放在 `.work/macos/voice-bench/`。用 `rime-flow-voice --wav` 回放，不开麦克风，每种设置跑 3 遍。

| 设置 | 短句 松键到候选 P50 / P95 | 长句 P50 / P95 | 峰值内存 |
| --- | --- | --- | --- |
| 2 线程（默认），说完即松键 | 60 / 62 ms | 48 / 62 ms | 437 MiB |
| 2 线程，提前 300 ms 松键 | 222 / 268 ms | 223 / 230 ms | 443 MiB |
| 4 线程，说完即松键 | 62 / 139 ms | 52 / 64 ms | 443 MiB |

“松键到候选”是收尾识别加尾音判定的时间（尾音按实时音频计），不含麦克风缓冲、socket 和候选框绘制；socket 往返实测 0.1–0.3 ms。提前松键时多出的时间几乎都在等话说完，这是设计行为。4 线程没有更快，反而有长尾，保持默认 2 线程。加载模型加一条短句约 1.0 秒（Windows 约 10 秒）。23 条音频总计 81.6 秒，整批处理 3.9–4.3 秒。

达到短句 P95 100 ms 的目标，和 Linux 隔离环境的 76–83 ms 同一水平。不建议走 CoreML 或 Metal：sherpa-onnx 2.0.4 的 macOS 静态库没有 CoreML 执行器，ONNX Runtime 没有 Metal 后端，模型又是 INT8 量化。

准确率：忽略空格、标点和大小写，23 条中 18 条完全一致。错的 5 条都是合成语音念英文词，如 Python 成“P 三”、GitHub 成“G Hive”、pull request 成“glow request”。这反映的是 TTS 的发音，不代表真人口述的准确率。

### 进度和下一步

已完成（`feat/macos`）：
- `voice/core/src/mic.rs`：AudioToolbox 输入队列，请求 16 kHz 单声道 16 位，由系统转换采样率。分帧逻辑有单元测试；真实录音还没跑过，因为第一次打开会弹麦克风授权窗。
- `voice/macos`：代理（socket、同用户检查、核心子进程、会话、视图）和 `Info.plist`。
- `src/lua.rs`：macOS 下 `luaopen_rime_mixed_voice` 返回一个“发一行、收一个视图”的函数。只连属于当前用户、目录权限 0700 的 socket，校验回答格式，4 秒超时，代理重启后自动重连一次，失败就放行按键。
- `lua/mixed_voice.lua`：macOS 分支。右 Option 按下和松开问代理，有视图时编辑键先交给代理，回答 `pass` 就放行并收起；输入上下文被清掉（失焦）时发 `focus`。视图放在一个零长度的段里，输入保持为空：鼠须管失焦时会把原始输入直接上屏，这样语音不会被误投。正在打拼音、或右 Option 与 Ctrl/Shift/Cmd 同按时不接管；代理没在运行时右 Option 照常工作。
- `macos/voice.sh`：`build` 组装 `Rime Flow Voice.app`（代理、核心、`Info.plist`，ad-hoc 签名，`codesign --verify` 通过），`install` 复制到 `~/Applications` 并按 `macos/voice.plist` 写入 LaunchAgent，`uninstall` 停止并删除。核心只有 arm64，所以这个 App 暂时只支持 Apple 芯片。

隔离验证（不开麦克风、不碰日用目录、不装 LaunchAgent）：
- `eval/voice_rime_macos.py` 用鼠须管自带的 librime 和 Lua、构建出的插件和真实代理，只把语音核心换成脚本。1.1.2（librime 1.16.0）和 nightly（1.19.0）各 13 项全过：按住显示“正在听…”、松开出整句、Shift 不切中英、方向键选词、数字换词、回车只上屏一次、核心依次收到 start/stop/accept、模拟鼠须管失焦（取原始输入再清空）不上屏且通知拒绝、继续打字作废并照常输入、拼音输入中不接管右 Option、代理退出后右 Option 交还应用。
- `macos/voice.sh install` 和 `uninstall` 在临时 HOME 下用假的 `launchctl` 跑通，LaunchAgent 参数在路径含空格、`&`、`<` 时正确。
- 代理单元测试 4 项，加上共用的 session/rime 测试共 21 项通过。

下一步是真机试用：`voice/fetch_model.sh` 已下载模型，运行 `macos/voice.sh install`，然后在 TextEdit 里切到鼠须管，按住右 Option 说话。第一次录音时系统会询问麦克风权限。要验证的是真实松键延迟、长按期间的界面、失焦作废，以及右 Option 被接管后对输入特殊字符的影响。

## 三端统一配色：Gruvbox Light

Windows 小狼毫、Linux Fcitx5（gruvbox-light 主题）和 macOS 鼠须管的候选框都用 Gruvbox Light：米黄底 `#FBF1C7`、深灰字 `#3C3836`、浅棕边框 `#D5C4A1`、灰色编号和注释 `#665C54`、高亮项为橙红 `#AF3A03` 底配米黄字，深色模式也用同一套。个人配置由 rime-sync 同步，不进本仓库。鼠须管的设置在 `~/Library/Rime/squirrel.custom.yaml`，注意 Rime 的颜色写成 `0xBBGGRR`：

```yaml
patch:
  style/color_scheme: gruvbox_light
  style/color_scheme_dark: gruvbox_light
  style/candidate_list_layout: linear
  preset_color_schemes/gruvbox_light:
    name: "Gruvbox Light"
    back_color: 0xC7F1FB                    # #FBF1C7
    border_color: 0xA1C4D5                  # #D5C4A1
    text_color: 0x36383C                    # #3C3836
    candidate_text_color: 0x36383C
    label_color: 0x545C66                   # #665C54
    comment_text_color: 0x545C66
    hilited_text_color: 0x033AAF            # #AF3A03
    hilited_back_color: 0xC7F1FB
    hilited_candidate_text_color: 0xC7F1FB
    hilited_candidate_label_color: 0xC7F1FB
    hilited_candidate_back_color: 0x033AAF  # #AF3A03
    hilited_comment_text_color: 0xC7F1FB
```

语音的预编辑和候选都画在鼠须管自己的候选框里，因此自动沿用这套配色；第二阶段的预览窗也按这几种颜色画。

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

`Ctrl+Space`（切到上一个输入法）和 `Ctrl+Option+Space`（轮换到下一个输入法）也是 macOS 的系统级快捷键（`com.apple.symbolichotkeys` 的 ID 60 和 61），不在鼠须管或万象的配置里，`install.sh` 也不会改它们。装好鼠须管后，到系统设置 → 键盘 → 键盘快捷键… → 输入法，检查这两项是否勾选、有没有和别的快捷键冲突。`Ctrl+Space` 只在最近用过的两个输入法之间来回切；不想误切到系统的“简体拼音”，可以把它从输入法列表中移除。

## 本机开发环境

`brew install rustup uv shellcheck`，然后 `rustup default stable` 和 `rustup target add x86_64-apple-darwin`。语音核心在 macOS 上用系统的 AudioToolbox 录音，不需要 PulseAudio。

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
