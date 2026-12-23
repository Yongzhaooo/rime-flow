# Rime Flow · 行云输入法

在 Rime 万象拼音里连续输入中文拼音和英文，按一次空格整句上屏；错了就按词改，不必重选整句。输入和学习都在本地完成。

行云是 Rime 插件。中文仍由万象转换，英文识别、错拼修正和个人术语由插件处理。仓库只带源码、测试和公开语料脚本，不内置第三方词典、个人词表或用户数据。

**下载**：安卓和 Windows 安装包都在 [Releases](https://github.com/Yongzhaooo/rime-flow/releases/latest)，由 GitHub Actions 自动构建和测试。

**Windows** 版是一个给小狼毫用的安装包，解压后双击“安装.bat”，不用装 Python 和 Rust，见 [Windows 说明](windows/README.md)。

**Android** 版是单个 App“行云输入法”，基于 [fcitx5-android](https://github.com/fcitx5-android/fcitx5-android) 二次开发（非官方版本），和桌面端共用混输算法。词库内置，首次打开可以选择是否启用离线语音。启用后才下载模型，按住空格说话，松开上屏。v0.1.0 是已暂停的 Trime 版，属于另一个 App。见 [Android 说明](android/README.md)和[跨平台架构](docs/architecture.md)。

**iOS** 版是实验版，基于 [fcitx5-ios](https://github.com/fcitx-contrib/fcitx5-ios) 二次开发（非官方版本），内置同样的词库和混输插件，没有语音，要自己签名安装，还没有在真机上验证。见 [iOS 说明](ios/README.md)。

## 桌面端快速开始

需要 Rust、Python 3.10+ 和 `pypinyin`，以及一份万象 18.4.0 用户目录。先复制一份用户目录再做实验，不要直接改日用目录。

```bash
python3 -B tools/bootstrap.py
python3 -m pip install pypinyin==0.55.0 psutil
cargo build --locked --release

# Linux Fcitx5 如果使用 Lua 5.5 的 librime-lua：
# cargo build --locked --release --features lua55

python3 -B tools/install.py install <万象用户目录副本> --terms examples/terms.tsv
python3 -B examples/check.py
```

`tools/bootstrap.py` 下载并校验固定的万象 18.4.0 词典和 cspell software-terms 词表，生成 Git 忽略的 `private/english.tsv` 和 `private/pinyin.tsv`；可用 `--wanxiang-dir`、`--wanxiang-zip`、`--cspell-dir` 复用本地文件，`--with-grammar` 同时下载万象 LTS 语法模型。安装、升级、卸载、Windows 小狼毫和 Fcitx5 的细节见[构建与安装](docs/setup.md)。

Windows 上可把 `python3` 换成 `py -3`，可执行文件为 `target/release/mixed-query.exe`。

## 让 AI 助手安装

把下面这段发给能操作终端的 AI 助手，它会按仓库文档在本机装好、部署并验证。桌面端需要一份万象 18.4.0 的用户目录；安装器只改 Rime 用户目录，不改系统文件。

桌面端（Linux Fcitx5 或 Windows 小狼毫）：

```text
请阅读 https://github.com/Yongzhaooo/rime-flow 的 README.md 和 docs/setup.md，帮我在本机安装并启用「行云输入法」（Rime 混输插件）。
先确认我的系统、已安装的 Rime 前端（Fcitx5 或小狼毫）和万象用户目录，备份要改动的配置；不要覆盖已有的个人词表、用户词典、自定义补丁和皮肤。
按文档运行 tools/bootstrap.py、安装 Python 依赖、构建插件，用 tools/install.py install 安装，然后重新部署并验证：输入 bangwocheckyixia 后按空格应得到“帮我 check 一下”。
装完告诉我改了哪些文件、备份位置和回滚命令。遇到失败先检查日志并说明原因，不要修改上游仓库，也不要推送。
```

Android（手机开启 USB 调试并连接电脑）：

```text
请阅读 https://github.com/Yongzhaooo/rime-flow 的 android/README.md，用 adb 帮我在手机上安装「行云输入法」。
先确认设备序列号和当前默认输入法，安装 GitHub Actions 构建的 rime-flow-android-arm64 APK。词库已内置，语音模型由 App 自己下载，不需要推送文件。
手机上已装过时直接覆盖安装；签名不同装不上时先停下告诉我，不要卸载或清空应用数据，那会丢失学习记录。
装完列出应用版本和 APK 的 SHA-256，启用输入法、设为默认和授予录音权限由我自己在手机上确认。
```

## 实际例子

下面是在隔离的万象副本、导入 `examples/terms.tsv` 后的真实引擎首选结果；输入串全部小写，按空格提交。

| 输入 | 首选结果 | 说明 |
| --- | --- | --- |
| `bangwocheckyixia` | 帮我 check 一下 | 基础中英混输 |
| `zhegeconfigurationyouwenti` | 这个 configuration 有问题 | 英文词进入中文句子 |
| `yongpythonxiegjiaobenbazhgeapiceyixia` | 用 python 写个脚本吧这个 API 测一下 | 长句；按 `Ctrl+R`、`b`、找到“把”后，可改成“把这个 API 测一下” |
| `wozaiyongherdr` | 我在用 herdr | 个人词表里的 `herdr` |
| `wozaiyongvscode` | 我在用 VS Code | 个人词表里的 `VS Code` |
| `yongclaudecode` | 用 Claude Code | 带空格和大小写的词条 |
| `yongcpp` | 用 C++ | 带符号的工程词条 |
| `damoxing` | 大模型 | 中文词条进入独立词典包 |

`examples/check.py` 会用切分命令行再验证五条输入：

```bash
python3 -B examples/check.py
python3 -B examples/benchmark.py
```

`examples/benchmark.py` 只测 `mixed-query --split` 的命令行切分，包含进程管道和 Python I/O，不含 Rime 转换、候选绘制或窗口延迟；它用来确认本机环境和示例可运行，不是完整输入法的性能数字。

## 实测基准

完整输入法的数字来自[验证记录](docs/verification.md)。各组数据来源和环境不同，不能合并成日常准确率。

| 测量 | 环境 | 结果 |
| --- | --- | --- |
| 混输首选 | 隔离万象 18.4.0，小狼毫 0.17.4 | ASCEND 口语 236 句：原版 0%，插件 61.4%（前六 69.1%）；React 文档 300 句：原版 0%，插件 58.7%（前六 65.3%） |
| 中文保护 | 同上 | ASCEND 438 句和 Tatoeba 600 句中，万象原本答对的 787 句全部保留 |
| 长混输逐键耗时 | 同上；第 21–64 键，P95 / P99 | 合并前 22.7 / 30.0 ms，合并后 17.2 / 21.8 ms；不含窗口绘制 |
| 37 键混输客户端耗时 | Linux Fcitx5 5.1.25，librime 1.18.0，P95 | 22.35 ms；其中引擎内 21.49 ms，不含屏幕绘制 |
| 改词菜单（可选） | 隔离研究环境，两批留出 P95 | 56.9 → 29.0 ms，42.4 → 17.5 ms；开关 `mixed_input/revise_fast_menu` 默认关闭，真实窗口仍待验证 |

完整实验方法、样本说明和剩余限制见[验证记录](docs/verification.md)。

## 功能与边界

- **整句优选**：Rime 1.17 起，8.4 MB 的本地模型从多个整句里挑最通顺的一句，并修正打错的键。测试中整句首选正确率从约 62% 升到约 73%，见[选型与测量](docs/sentence-model.md)。
- **整句改词**：默认按 `Ctrl+R` 进入改词；方向键按词移动、近期学习、局部重切和跨词候选都是可选项，见[局部改词](docs/revision.md)和[方向键与近期学习](docs/r4-edit.md)、[近期学习](docs/r4-learn.md)。
- **个人词表**：`terms.tsv` 每行是显示词、显式小写输入代码和权重。安装 `--terms examples/terms.tsv` 即启用；`C++`、`Claude Code`、`VS Code` 等扩展显示名保留原样，中文词会生成 `mixed_terms` 词典包。详见[个人词表](docs/setup.md#本地个性化)。
- **离线语音**：[Android](android/README.md) 支持按住说话和点麦克风自动停录；[Linux Fcitx5 实验版](voice/README.md)和 [Windows 实验版](voice/README.md#windows-实验版)按住右 Alt 说话，松开后需确认。各端共用识别和清洗逻辑，交互不同。
- **限制**：自动混输处理 64 个以内小写字母，中间有标点、数字或双拼时不介入；英文词本身也是合法拼音时可能判错，例如 `womenyongrustzhongxiele`；拼音错键修正对打错一个键的整句约能修对四成，多处打错时更难。详见[验证记录](docs/verification.md)。

## 文档

[构建与安装](docs/setup.md) · [产品与状态](docs/overview.md) · [当前进度](docs/wayfinder.md) · [架构](docs/architecture.md) · [局部改词](docs/revision.md) · [整句模型](docs/sentence-model.md) · [语音输入](voice/README.md) · [路线图](ROADMAP.md) · [问题反馈](https://github.com/Yongzhaooo/rime-flow/issues)

## 许可与来源

项目代码按 [GPL-3.0-or-later](LICENSE) 分发。构建数据来自 [rime-wanxiang](https://github.com/amzxyz/rime-wanxiang) v18.4.0（CC BY 4.0）和 [cspell-dicts](https://github.com/streetsidesoftware/cspell-dicts) 的 software-terms 列表（MIT）；整句模型来自 [chinese-ime-lm](https://github.com/metasequoiaime/chinese-ime-lm)（Apache-2.0）；测试语料来源和许可见[验证记录](docs/verification.md)。仓库不包含第三方词库、用户数据、上游二进制或模型，分发编译产物时须自行核对依赖许可和数据授权。
