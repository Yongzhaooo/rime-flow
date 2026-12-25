# 行云语音

[Android 行云键盘](../android/README.md)首次打开时可选择是否启用离线语音，也能稍后从设置开启。启用并下载模型后，长按空格说话，也可以点麦克风，停顿后自动结束。松开后整句直接上屏，不提供桌面版的选词。

以下操作和延迟数据针对 **Linux Fcitx5 实验版**。按住右 Alt 说话，松开出候选，确认才上屏。功能和延迟测试在隔离环境完成，真实麦克风的效果还在试用。

| 操作 | 结果 |
| --- | --- |
| 按住触发键 | 打开麦克风，边说边显示识别结果 |
| 松开 | 出现一条候选。话音未落时会继续听到静音为止，最多 0.5 秒 |
| 空格、回车 | 上屏。没在选词时按 1 也可以 |
| 左右方向键 | 短句逐词移动；超过 20 字时只跳英文。右键从头找，左键从尾找 |
| 上下方向键、数字 | 换当前词。退格删掉当前词，再按一次恢复 |
| Esc | 选词时先恢复原句，再按一次取消 |
| 切换窗口或输入框 | 取消，不留下任何文字 |
| 继续打字 | 放弃候选，按键照常生效 |

桌面长句如“帮我检查这个 comit 里新增的 API 有没有问题”，按右键选中 `comit`，再按右键直接到 `API`。数字 1 保留原词，其他编号可选拼写或近音建议。按空格或回车才提交整句。没有英文的长句只显示整句候选。

密码框不录音。正在打拼音时按触发键不起作用。音频和文字只在内存里，不联网，也不写进[诊断日志](#报告问题)，除非打开下面的“保存录音”。

## 安装

需要 Rust、C++20 编译器、Fcitx5 和 PulseAudio 的开发文件（PipeWire 的兼容层也可以）。首次编译会从 sherpa-onnx 的发布页下载它的静态库。

```bash
cd voice
./fetch_model.sh ~/.local/share/rime-flow/voice-model
make -C fcitx5 core
make -C fcitx5 install
```

这会装进当前用户的 `~/.local`，不需要管理员权限。想给所有用户安装，用 root 运行 `make -C fcitx5 install PREFIX=/usr`，模型放到 `/usr/share/rime-flow/voice-model`。

然后重启 Fcitx5。在 KDE Wayland 下它由 KWin 启动，不要用 `fcitx5 -r`，否则会失去与 KWin 的输入法连接。注销再登录，或在“系统设置 → 虚拟键盘”里先选“无”再选回 Fcitx 5。

在 Fcitx5 配置的“附加组件 → 行云语音”里取消“启用语音输入”并应用，当前录音或候选作废，核心退出，右 Alt 还给应用。重新勾选后，下次按键启动核心。触发键、模型目录和 Rime 目录也在这里改。

## Windows 实验版

Windows 上行云语音在系统托盘运行。按住右 Alt，麦克风打开后显示“正在听…”，听到的文字随即替换这行提示。预览跟随系统光标，应用没有提供光标时显示在窗口下方。松开并完成识别后才出现整句候选。空格、回车或整句状态下的 1 确认上屏。切换窗口或输入框会取消语音。小狼毫正在显示拼音候选时不启动录音，UI 自动化报告为密码框的输入框也不录音。

使用小狼毫时，整句和逐词候选显示在小狼毫的候选框里，确认后由小狼毫上屏。这需要混输插件的 `lua/mixed_voice.lua`（随 `tools/install.py` 安装）。其他输入法和英文键盘使用行云语音自己的候选窗。两种窗口都保留退格删词前的选项和编号，按数字可直接选回对应词，再按退格恢复原词。小狼毫始终高亮一项，因此用〔已删〕标明删除位置。

需要 Python 3、Rust，以及 MSVC 生成工具或 [llvm-mingw](https://github.com/mstorsjo/llvm-mingw)。不装 Visual Studio 时用 llvm-mingw 和 gnullvm 工具链，并把 llvm-mingw 的 `bin` 放进 `PATH`：

```powershell
winget install MartinStorsjo.LLVM-MinGW.UCRT
rustup toolchain install stable-x86_64-pc-windows-gnullvm
python -B -X utf8 voice/windows/install.py install --toolchain stable-x86_64-pc-windows-gnullvm
```

不需要管理员权限。安装器编译核心和前端，连同 sherpa-onnx 的 DLL 复制到 `%LOCALAPPDATA%\rime-flow\voice`，下载并校验模型到 `%LOCALAPPDATA%\rime-flow\voice-model`（已下载的压缩包用 `--model-archive` 复用），设为登录时启动并立即运行。核心加载模型约 10 秒，之后常驻约 400 MiB。`check` 检查安装状态，`uninstall` 移除程序和开机启动，加 `--remove-model` 同时删除模型。

托盘菜单“启用语音输入”立即切换并记住选择，不用重启小狼毫。关闭时取消当前会话、关闭麦克风和核心，托盘保留。保存设置失败时，这次切换仍生效，重启后按原配置运行。

托盘菜单“设置…”打开 `%APPDATA%\rime-flow\voice.ini`。手工修改触发键、核心、模型、Rime 目录或录音目录后，退出再重新启动托盘程序。需要用右 Alt 操作快捷键或用 AltGr 输入符号时，可以把触发键改成 `RCtrl`、`F13` 等。词库读取 `%APPDATA%\Rime`，规则与下一节相同。

如果 Windows 收到了右 Alt 的按下事件，却没收到松开事件，普通打字也会触发 Alt 快捷键。行云语音只拦截自己接管的按键对应的松开事件。即使录音期间有一次重复按下传给了 Windows，也会让 Windows 收到松开事件，同时结束录音。`voice/windows/tests/gui.py` 覆盖了漏掉首次按下和漏掉重复按下两种情况。

`voice/windows/tests/gui.py` 用脚本化的核心在真实窗口里检查自绘候选窗和小狼毫候选框两条路径的上屏、逐词改、失焦作废、继续打字和 Esc 取消。它会抢占焦点、切换测试窗口的键盘语言并模拟按键约半分钟，运行期间不要操作电脑。`eval/voice_rime.py` 不开窗口，直接用小狼毫的 `rime.dll` 在用户目录的副本里检查 `lua/mixed_voice.lua`。

## 词库

语音自动读 Fcitx5 的 Rime 用户目录（`~/.local/share/fcitx5/rime`），不用另外登记：

| 文件 | 用途 |
| --- | --- |
| `mixed-input/terms.tsv` | 专名和术语，识别时优先考虑，英文不分大小写。与行云打字共用，改完下一句就生效 |
| `mixed_birds.dict.yaml` | 鸟类词库；模型词表能编码的词条进入识别热词，全部词条进入逐词替换，单个汉字鸟名也会读取 |
| `dicts/*.dict.yaml` 和目录下的其他 `*.dict.yaml` | 选词时的中文候选，例如万象词典和从其他输入法导入的词。重启 Fcitx5 后生效 |
| `mixed-input/english.tsv` | 选词时拼写相近的英文候选 |

总被听错的专名，在 `terms.tsv` 里加一行，用 Tab 分隔写法、读音和权重，例如 `Slay the Spire`、`slaythespire`、`2`。语音只看写法。“Slay the Spire” 常被听成 “Slade Spire”，因为连读时两者几乎一样，只有词表能区分。两个字母以内的英文和单个汉字会被忽略，最多 2000 行。大量普通词放进来没有明显好处。

开发和游戏常用词有一份公共热词表 [`data/voice_terms.txt`](../data/voice_terms.txt)，编进语音核心，和个人词表一起参与识别与逐词替换，同一个词以个人词表的写法为准；它不影响键盘打字。

常见科技专名的写法另有一份公共名单 [`data/tech_names.txt`](../data/tech_names.txt)，编进语音核心，各平台都生效：模型逐字母写出的 `C P U`、拆开的 `git hub` 会写成 `CPU`、`GitHub`。只有字母完全对上才改写，听错的词（例如 `GITHB`）不猜。按位念出的号码写成数字，例如“二幺六”写成 216；只处理含“幺”（或误写成“夭”）的三位以上号码。名单里没有的连续大写字母也会合并，`A B C` 这种按顺序数的选项除外。单个大写字母和后面的整数会连起来，`A 幺五零二` 写成 `A1502`，`M 4 Pro` 写成 `M4 Pro`；数量、日期、小数和英文句子里的数字不动，`iPhone 16`、`RX 7900` 这类多字母名称也保留空格。需要连写的型号可以按想要的写法加进 `terms.tsv`。`terms.tsv` 里带大写的写法优先于公共名单。公共名单不作为识别热词：在 62 句合成语音上，加进热词只多对 1 处。

语音侧仍只读取 `terms.tsv` 第一列，最多 2000 行、1 MiB；它额外接受大小写和常见工程符号，例如 `C++`、`C#`、`.NET`、`path/to`。sherpa 的 `:`、`#`、`@` 保留标记不直接进入内联热词，`/` 词以等价的空格短语参与识别，原始写法仍用于逐词替换。除 `mixed_birds.dict.yaml` 外，其他 `dict.yaml` 只用于逐词替换，不参与识别热词。模型词表里没有的生僻鸟字无法作为热词编进识别，例如 `𫛭`；这类词只在有逐词替换界面时作为候选出现。领域词表（AI、代码工程和网络热词）仍需扩充，深蓝词库转换格式的解码列为长期支持。

卸载用 `make -C fcitx5 uninstall`，再删除模型目录并重启 Fcitx5。不影响拼音输入。

## 进展与性能取向

长短按语气助词清洗和专名整理前的识别结果计算，每个 Unicode 码点算一字。长句里只选含英文字母的片段，跳过中文、纯数字和标点。移动时保留已选的替换，选词时按 Esc 撤销整句的改动。详见[验证记录](../docs/verification.md#桌面语音与本机回放)。

取舍顺序是速度、准确率、内存。短句从松键到候选的 P95 目标是 100 ms 以内，早期隔离基线为 81 ms。常驻内存约 460 MiB，400 到 500 MiB 都可以接受，不为省内存牺牲准确率。

不安装 Rime 也能单独转录 16 kHz 单声道 WAV。运行 `rime-flow-voice --model 模型目录 --wav 文件.wav`，每行第三列是清洗后的整句；标准输出包含明文，请勿把它写入共享日志。需要个人词表时另加 `--rime 目录`，放在 `--wav` 之前。

## 环境降噪

各平台共用 `voice/core/src/enhance.rs`：RNNoise（纯 Rust 的 `nnnoiseless`，BSD-3-Clause）把麦克风的声音降噪后交给“说完了没有”的判断，识别本身仍听原声。这样嘈杂环境里松键后不必等满 500 ms，识别准确率不受降噪失真影响。占 Apple M5 单核约 0.4%，延迟 10 ms。`--enhance off|tail|denoise` 可改，默认 `tail`；`denoise` 让识别也听降噪后的声音。

依据是 `eval/voice_noise.py`：23 条公开合成句压到 -34 dBFS（机场休息室实测的说话音量），各混入 3 次空调声式的稳定噪声或旁人说话声，信噪比 10 dB 和 5 dB，每种条件 69 段。

| 条件 | 不处理：字错率 / 松键等待 | `tail` | `denoise` |
| --- | --- | --- | --- |
| 无噪声 | 4.2% / 20 ms | 4.2% / 20 ms | 4.2% / 20 ms |
| 稳定噪声 10 dB | 8.9% / 500 ms | 8.6% / 20 ms | 7.9% / 20 ms |
| 稳定噪声 5 dB | 9.6% / 500 ms | 9.8% / 20 ms | 14.2% / 20 ms |
| 旁人说话 10 dB | 10.5% / 498 ms | 10.5% / 270 ms | 9.9% / 270 ms |
| 旁人说话 5 dB | 24.4% / 494 ms | 24.1% / 387 ms | 22.6% / 387 ms |

识别听降噪后的声音在三种条件下略好，但稳定噪声 5 dB 明显变差，所以默认不这样做。把说话音量拉到 -20 dBFS 的增益对这个模型没有效果、反而放大旁人说话声，没有保留。合成语音和人工混噪只说明方向，真人录音的效果待保存录音后复核。

## 保存录音

默认关闭。填入“保存录音和识别结果的目录”后，确认或放弃候选时，核心在后台把录音与文字加密存为一条 `.rfv`。出候选前取消不保存。清空设置会停止保存，不删除已有记录。密钥或目录不可用时不回退到明文。保存失败不撤销已上屏的文字。每小时语音约 115 MB。

macOS 用 `macos/voice.sh install --keep [目录]` 打开（默认 `~/Library/Application Support/rime-flow/recordings`，权限 0700），不带 `--keep` 重装即关闭；密钥经 `/usr/bin/security` 存进登录钥匙串，服务名 `rime-flow-recordings`。Linux 需要 `secret-tool` 和可用的桌面密钥环（Secret Service），请连同目录里的隐藏文件 `.voice-key-id` 一起保留；真正的密钥在密钥环中。Windows 使用当前用户 DPAPI。仅复制目录到另一台设备不能恢复录音。它们不隔离能以同一系统用户身份访问密钥的程序。升级前的 WAV 和 TSV 不会被自动改写、加密或删除。

只在需要核对时运行 `rime-flow-voice --export-recordings 加密目录 不存在的新目录`。**导出目录是明文**，包含 16 kHz WAV 和 `recordings.tsv`（文件名、秒数、`accept` 或 `reject`、`recognized` 和 `spoken`）。用本机私有目录，不要放入仓库或同步盘。导出中断时可能已有部分文件；重试要另选新目录。

上屏不等于识别正确，拿来当测试集之前要先核对并填好 `spoken`。语音核心在候选显示和提交前会清理明确的填充词；原始识别结果仍写入 `recognized`，自动清洗不算用户改词，不会填入 `spoken`。

## 报告问题

桌面语音核心在本机写一份诊断日志，不会上传。[提交问题](https://github.com/Yongzhaooo/rime-flow/issues)时可以自己打开看过，再决定是否附上：

- Linux：`~/.local/state/rime-flow/voice.log`（设了 `XDG_STATE_HOME` 时在该目录下）
- Windows：`%LOCALAPPDATA%\rime-flow\voice.log`

每行是 Unix 时间、进程号、事件名和数字，例如 `final audio_ms=5760 wait_ms=74 empty=0 shrunk=0`。`wait_ms` 是松键到出整句的时间，`empty=1` 表示什么也没听出，`shrunk=1` 表示最终结果比最后一次预览短，可能漏了词；预览没来得及显示的漏词不会标出。每句另有一行 `audio open_ms=… wall_ms=… frames_ms=…`：`open_ms` 是按下到麦克风送来第一帧的时间，这之前说的话没有录到；`frames_ms` 明显小于 `wall_ms` 说明设备丢过音频。另记启动版本、模型加载、麦克风和保存失败，以及崩溃在源码中的位置。不记录识别文字、录音、词表、路径、设备名和系统报错原文，但能看出什么时候用过语音、每次说了多久。

达到约 256 KB 时换新文件，只留一份旧的 `voice.log.1`，随时可以删除。启动前把环境变量 `RIME_FLOW_LOG` 设为空就不写日志，设为文件路径则写到那里。Linux 上核心无法启动或意外退出时，Fcitx5 自己的日志另有一行 `voice core`，只含错误码或退出状态。

Android 版在行云输入法右上角菜单的“关于 → 语音诊断日志”里查看，看过后可以复制到问题里，也可以清空。它记录同类事件，另列出输入法版本、系统版本、设备型号和最近几次进程退出的原因编号。日志在应用私有目录，不进系统备份，新旧两份合计约 64 KB。

## 可复用接口

`voice/core` 同时是 Linux 语音进程的底座和可被其他 harness/agent 直接依赖的 Rust crate。它不依赖 Android、PulseAudio 或候选窗口，前端只需提供归一化的 16 kHz 单声道 `f32` 帧：

```rust
use rime_flow_voice::{Asr, Options, Session};

let asr = Asr::load(&model_dir, &Options {
    threads: 2,
    rime: Some(rime_dir),
    hotword_score: 1.5,
})?;
let mut session = Session::start(&asr);
session.accept(&pcm_frame)?; // partial text is returned when it changes
session.release()?;
while !session.poll_tail(&tail_frame)? {}
let text = session.finish()?;
```

`Session` 拒绝无效顺序，例如未 `release` 就 `finish`，或释放后继续 `accept`。Android JNI 已经依赖这个 crate；Linux 的 stdin/stdout 行协议保持不变。这样外部 harness 可以直接重放 PCM、检查 partial/final 文本和取消边界，不需要启动 Android 输入法或 PulseAudio。

## 结构

- `core/`：共享的 Rust 识别库与桌面进程。库负责流式会话、词表、清洗和选词；进程负责录音与 stdin/stdout 协议。第一次使用时启动，之后常驻，连同万象词典约占 460 MiB 内存。协议见 `core/src/main.rs` 开头。
- `fcitx5/`：按键、候选、确认、取消。
- `windows/`：Windows 托盘前端，按键逻辑在 `src/session.rs`，与 `fcitx5/` 一一对应，可在任何系统上单元测试。
- `android/`：Android JNI 桥。行云键盘在输入法进程内录音，调用 `core/` 的识别、词表和清洗逻辑，只返回整句，不生成桌面端的逐词候选。
- `tests/`：在独立的 Fcitx5、虚拟麦克风和会话总线里运行，不接触正在使用的输入法。

```bash
export MODEL=模型目录 AUDIO=录音目录
tests/sandbox.sh 新目录 cases.py confirm        # 还有 focus、failure、terms、rime（需设 RIME）、speed，以及需设 KEEP=1 的 keep、revise
tests/sandbox.sh 新目录 cases.py panel          # 与 Windows 共用 tests/panel.txt 的改词和恢复用例
NO_FCITX=1 tests/sandbox.sh 新目录 windows.py niri firefox
```

`AUDIO` 需要 `zh`、`en`、`yue`、`long`（约 27 秒）、`zero`（静音）、`noise`、`click` 七个 16 kHz 单声道 WAV。`speed` 要在空闲的机器上单独运行。`toggle` 验证启停与按键配对，`save_error` 验证保存失败不影响打字。`KEEP=1` 的沙箱需要 `secret-tool` 与 `gnome-keyring-daemon`，使用独立会话和临时密钥环；未全局安装后者时，可用 `KEYRING_USR` 指定其解包后的 `usr` 目录。

代码为 GPL-3.0-or-later。[X-ASR](https://github.com/Gilgamesh-J/X-ASR) 模型和 [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) 为 Apache-2.0。
