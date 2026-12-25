# 当前位置

> 本页是项目身份、当前状态、焦点和恢复限制的唯一入口；详细事实由产品需求、架构、路线图、验证报告和语音说明各自维护。

**项目身份**：Rime Flow · 行云输入法，源码仓库 `rime-mixed-input`。主路线是 Rime/万象中英混输与局部改词（`mixed_split` 为键盘混输默认路线，`mixed_input` 仅作对照）；Windows 小狼毫、Linux Fcitx5 和 Android fcitx5-android 是正式前端，Trime 暂停。桌面语音仍是实验路线，Android 语音已作为日用前端能力接入。`rime-sync` 是个人配置同步仓，不是本项目源码、状态或数据入口。

**项目目标**：在原有 Rime 方案里连续输入中英文，少改选，改一处不重选整句。见[产品需求](product.md)、[概览](overview.md)、[架构](architecture.md)。

更新于 2026-12-23。试用步骤见[构建与安装](setup.md)。

## 当前判断

- **键盘混输**：保留 `mixed_split` + 万象转换 + 64 字母默认上限；`mixed_input` 只作对照；R8-A 不合入。R10-A v1 独立复算也建议保留当前路线和 64，候选数 0；本轮只有切分器诊断与归档复算，尚未跑真实引擎或新留出。
- **整句模型与错键修正**：2026-12-21 起默认开启，手机和电脑共用 8.4 MB 字符模型，Android 改为自己编译 librime 1.17.0。维护者的小米已安装，Linux 日用目录已升级并重新部署。电脑保留万象语法模型，用户确认没有明显性能压力。待办：真人错键、低端手机和上文利用。数据与选型见[整句模型](sentence-model.md)。
- **Windows 安装包**：2026-12-21 起 `windows/build.sh` 在 Linux 上产出免编译的 zip，配合官方小狼毫 0.18.0。Wine 和 GitHub Actions 的 Windows Server 2022 上，安装、升级、卸载和引擎测试都已通过，应用窗口、候选框和耗时待真机验证。CI 在推送相关文件后自动打包并测试，`v*` 标签会把 APK 和 Windows zip 一起附到 Release。macOS 见下一条。
- **macOS（2026-12-25，分支 `feat/macos`，未推送）**：沿用官方鼠须管，插件链接鼠须管自带的 Lua。键盘混输和语音都已装进维护者本机的鼠须管 nightly 日用：语音由 `Rime Flow Voice.app`（LaunchAgent）录音识别，按住 Rime 的 `Alt_R` 说话，松开出整句候选。维护者把 Option 和 Command 对调过，实际按的是物理右 Command。隔离测试和实测数字见 [macOS 说明](../macos/README.md#语音)。触发键固定为右 Option，不做右 Command 选项（2026-12-25 与用户商定）；`macos/voice.sh install` 检测到修饰键被改过时，会提示该按哪个物理键。待查：维护者反映真机识别错字偏多（多为同音字，如“待办”成“呆板”），已在诊断日志加麦克风打开耗时和丢音对照，语音核心已在各平台默认用 RNNoise 只辅助判断说完（识别仍听原声），嘈杂环境松键等待从约 500 ms 降到 20–390 ms，准确率不变，见[语音说明](../voice/README.md#环境降噪)。维护者本机已用 `macos/voice.sh install --keep` 打开实验模式加密保存录音，下一批真机句子用来区分录音问题（音量偏低、丢音、开头没录到）和模型问题，必要时导出后在 Linux 管线上对照。
- **R8-B edit**：已合入主分支，开关 `mixed_input/revise_fast_menu` 桌面默认关闭，Android 内置方案已开启。新增 `lua/mixed_revise_menu.lua` 并接入 `mixed_split.lua`，`tools/install.py` 的安装、升级和卸载清单已包含该模块；隔离引擎回归、27 个直接相关 Python 测试和 Cargo 检查通过。两批留出 P95 分别 56.9→29.0 ms、42.4→17.5 ms，逐键可见差异 0；Linux 隔离 GTK 3 窗口验证了开关两态，Windows 小狼毫窗口仍待验证，桌面保持默认关闭。length 结论：不建议自动改默认 64。
- **R8-C**：已收卷，判决**保留 BASE**，不合并候选 Y1（两批留出只有一批越过冻结阈值）。附带发现 librime-lua 每次翻译后全量 GC，约 6 ms/键，属于上游问题，不是本路改动。
- **R9 语音**：Linux 和 Windows 桌面实验版已支持独立开关与加密保存。Linux 隔离 Fcitx5 和 KWin/GTK 3 窗口通过，Windows 在 Wine 下通过前端与小狼毫引擎测试，仍需真机。91 条本地录音已做[回放对照](verification.md#桌面语音与本机回放)，不能据此推算日用准确率。
- **Android 底座**：用户 2026-12-21 决定换到 fcitx5-android，Trime 版暂停。验证环境为 Android 15 x86_64 模拟器、官方 0.1.3 APK 和万象 18.4.0：混输库放进 Rime 插件 APK 后加载成功，4 句测试的首选与桌面引擎一致，空格左右滑可进入就地改词。`custom_phrase` 只有 1 条时 librime 重建词典会崩溃（3/3），20 条时正常（4/4）。已合成单个 App“行云输入法”（`io.github.yongzhaooo.rimeflow`，约 48 MB，内置万象，上滑输入、振动默认开启），构建见 [android/README.md](../android/README.md)。模拟器全新安装后混输、改词和上滑通过；小米 25019PNF3C 已装调试签名的试用包，键位已按讯飞 26 键调整并接回离线语音，模拟器通过，真机识别和手感待用户试用。CI 已在 GitHub 编出正式签名包（`571e8a5`，签名与 v0.1.0 相同），模拟器全新安装后混输通过；用户手机上仍是调试签名的试用包，换正式包需卸载重装；三星振动和延迟尚未验证。语音模型改为 App 内自动下载：模拟器上完整下载、断点续传、移动网络询问、坏文件换源，以及屏蔽 Hugging Face 后改走 ModelScope 都已通过；中国大陆只用外部探针确认了 ModelScope 可达，没有实机下载过。青绿色主题、左下角切换键和控制中心“切换输入法”按钮已在模拟器通过，用户 2026-12-21 在小米上试用后确认没有问题；应用内已加入二次开发、许可和隐私说明，下一步由国内用户试用。
- **Trime 版（已暂停）**：以 Trime 3.3.13 为基线，26 键布局、工具栏、长按空格、点击麦克风和 JNI 离线语音已经在 Android 17 arm64 手机上安装使用；用户主题从应用专属 Rime 目录加载，坏主题回退并记录加载错误。`build-trime.sh` 已锁定上游 commit 和补丁校验，正式本地 Fork 已建立在 `.work/android/trime-fork`，分支和提交见 `android/trime-fork.lock`。首次安装与日常升级脚本已分离，升级只覆盖项目公共文件，不覆盖个人词表、用户词典、自定义补丁和用户主题。公共起步词库目前只有 `android/starter/public-starter.dict.yaml` 的 4 条占位音节，尚未接入方案，不能算可用词库。Android 语音目前只做整句确认；共享 `voice/core` crate 已抽出无 UI 会话 API，JNI 在松键后通过 `poll_tail` 处理尾音，供 Android、Linux 和外部 harness/agent 复用。不同厂商的键盘振动真机回归仍待完成，远端 Fork 尚未推送。Wanxiang、X-ASR 模型和个人词表不进 APK。
- **R10-B 本机数据**：91 条冻结快照中，9 条是用户唯一不确定、已提供校正稿的条目；其余 82 条用户确认基本可信，可用于后续训练或调参，不需要继续扩样听音。交付包的严格 manifest 仍只列 9 条 `confirmed`，82 条按原任务规则标为 `exclude`；训练或调参另开任务时应基于 91 条快照加 9 条校正生成数据视图，不改原始交付证据。

## 当前焦点

**待用户交接给本机 Claude Code**：请让 Claude 读取 `/tmp/tmp-2026-12-22-rime-flow-claude-M742rN.md`，接手[语音准确率与双句漏词](verification.md#合成英语句尾对照2026-12-22)、[长句混输与 64 字母上限](round11/duet-a.md)、[旧录音、学习文件和宿主词典的隐私边界](product.md#聊天和语音隐私)。交接稿基于已推送的 `63351cf`；先核对当前分支和[后续语音结论](round12/README.md#两卷验收与决定)，只接未完成部分。私人数据留在本机，交接不含推送或发布授权。

**本机隐私保护**：Android 剪贴板历史通过[真实库迁移、熄屏唤醒与密钥失效](verification.md#android-剪贴板升级和剪切)。桌面新录音和 Windows 候选交接文件已加密。学习偏好默认不落盘；旧配置显式要求写文件时仍是明文，旧 WAV、TSV 和宿主词典没有自动迁移。系统剪贴板不受保护，[跨应用私有复制暂缓](../ROADMAP.md#android-前端收尾)。仍需核对恢复、历史迁移和完整[性能口径](product.md#聊天和语音隐私)。

**Android 产品范围（2026-12-22）**：[符号单次返回、左栏和锁定](../android/features.md#日常输入与工具栏)、选区保护和图片主题功能键对比度修复已装入一加测试用户。Android 15 无头模拟器验证同签名 x86_64 包 1474 → 1524 升级、图片背景、边框与剪贴板。主控保留 `.work/r9-accept.hun2c46Y/android/` 的双架构测试包和校验文件，arm64 SHA-256 `a184eb838bd6d35488d9e303c6ddf0d7c7cd7c98a2d47da59dd938c96bfe5fc0`。正式签名验收后清理，2027-01-15 复查。联想 TB321FU 先前验证的是旧测试包，独立用户和应用已移除。

**常驻实机：一加 PHP110，Android 16。** 复用 Android 用户「行云测试」（本机 ID 11），不要例行建号、清库、卸载或重装。用 `adb devices -l` 选唯一 `model:PHP110`，全程 `adb -s "$serial"`。先核对型号、`pm list users` 中的名字和 `am get-current-user`，需要时切到 11 并等 USB 重连，再核对。主用户 0 不装测试包、不改默认输入法。仅用合成数据；初装、迁移、故意损坏密钥的用例留给一次性模拟器。

本机 `.work/phone-php110/` 保留独立签名的行云和测试编辑器、`SHA256SUMS` 和编辑器测试密钥。行云用本机标准 Android debug 签名，不是正式签名。用 `pm path --user 11` 核对包摘要；相同直接运行，不同先核对签名和版本，只对变化的包用同签名 `pm install -r --user 11` 覆盖更新。签名不符时保留现场。竖屏基线为语音关闭、无边框；检查入口 `adb -s "$serial" shell am instrument --user 11 -w -e mode disabled net.rimeflow.check/.KeyboardCheck`，须同时看到 `result=FLOW_OK` 和 `INSTRUMENTATION_CODE: -1`。横屏用 `landscape`，编辑用 `edit`。切回主用户再切回 11 已验证两包摘要及更新时间不变，`clips-read` 能粘贴已保存的合成历史。此前独立用户的 `clbdb`、WAL 和共享内存未检出合成明文标记；剪切验证覆盖“只复制”的测试宿主，未在小红书内验证。

一加已实测稍后启用、下载模型、开麦、取消不插字，已撤销权限并恢复语音关闭。复测开麦时，先从设置返回桌面并确认焦点已经切走，再启动 `mic-cancel`。合成语音 JNI 的双句样本仍有[漏词](verification.md#合成英语句尾对照2026-12-22)。仍需真人口述、小米、三星、国内网络和实际备份恢复。最近核对的远端 [Checks](https://github.com/Yongzhaooo/rime-flow/actions/runs/50913769552) 为 `62acca784`，[Android APK](https://github.com/Yongzhaooo/rime-flow/actions/runs/50897351695) 为 `dedc1724f`，不覆盖此候选；公开推送和发布另需授权。`63351cf` 的 Android APK 检查段错误，原因是 `speech.py` 没有声明 eSpeak 的指针参数，已在 `21ee350` 修复，CI 越过该处并通过语音 JNI 检查，随后停在导入主题图片的裁剪步骤，已放宽该步等待，待下次 CI 验证。

**R8-B edit 收尾**：[桌面引擎和 Linux 窗口对照](verification.md#混输与局部改词复核)已完成。仍要在 Windows 小狼毫的实际窗口检查改词菜单、失焦提交和回退，再决定是否默认开启。

**R10-A 后续**：交付包已归档 `.work/round10/accept/`（`r10-duet-a.zip`、`r10-duet-a.cold-receipt.md`、`r10-duet-a.zip.txt`），外层 SHA-256 `f9497dddaadff95d12d9cc6491763cf5d0a633e59b4140d2304d6ace01958070` 与回执一致，卷内 41 项 `SHA256SUMS` 通过。用户已同意安装锁定的系统开发库；可据此开始 v2 引擎证据。静态问题：`lua/mixed_split.lua` 中残串切分与整段读法的两处上限仍写死 64，未跟随 `max_len`；长句上屏英文大小写仍需引擎核实。

**R10-B 数据状态**：`.work/r10-b/delivery/SHA256SUMS` 全部通过；91 行快照的前 90 条前缀摘要与基线一致；9 条用户校正与交付包 9 条 `confirmed` 的文件名、`final_spoken`、`reviewer` 一致；`training-manifest.tsv` 9 行的 WAV 摘要与快照对齐。原始 TSV/WAV 只读，私人录音内容不进入仓库。

**R12 离线语音选型（接 R9）**：[两卷验收与决定](round12/README.md#两卷验收与决定)。已复算两卷并断网复测，保留 X-ASR 480 ms 四路。9 条校正的混合编辑数：现版 26、剪枝前加分 22、Nano 46、Qwen 1.7B 中文门控 32；后者英文片段更准，中文分歧待独立复核。桌面和手机可选不同模型，100 ms 目标不变。主控持有 `.work/r12-claude/`，两卷与本机环境保留供复验，2027-01-05 复查，不自动删除。双句[收尾漏词](verification.md#合成英语句尾对照2026-12-22)仍未修复；[诊断日志](../voice/README.md#报告问题)只作线索。

**Android 语音直接上屏与两列常用符号（2026-12-25）**：[验证记录](verification.md#android-语音直接上屏与两列常用符号)。用户认为手机上选词再上屏有延迟，改回松开直接上屏；符号面板左侧加了第二列 `\`、`/`、`~`。符号组已由用户确认，未装到手机。下一步选一台手机试用。

**语音改词与小米升级**：[桌面回归和手机安装回执](verification.md#桌面长句改词与小米升级)。`a1fa0bd` 的桌面长句英文跳转已在 Linux 隔离环境验证，未更新日用桌面。小米同签名覆盖至 `dev-a1fa0bd`（1732），仍为原版 X-ASR 480 ms，松开直接上屏。未验证本版真机口述；[手动改选收益](round12/README.md#模型外纠错上限)不适用于手机。主控保管 `.work/android-out/xiaomi-a1fa0bd-bbidfikB/` 的升级包和 `.work/english-ui-s33rjABN/` 的隔离现场，后续版本验收后清理，2027-01-05 复查。

**Trime 维护路径（已暂停）**：已完成本地 Trime downstream Fork，并将语音识别抽成无 UI、无 PulseAudio 依赖的 `voice/core` Rust crate，Android JNI 已复用同一会话 API。`voice/core` 会在新底座上继续使用。

## 下一步顺序

 1. **R8-B edit 真实窗口验证**：补 Windows 小狼毫开关两态和常用应用试用。R8-C 保留 BASE，不合并。
 2. **R10-A v2**：在隔离研究环境安装已获同意的系统开发库，按 REPORT/REPRO 构建锁定引擎；先跑 `smoke.py` 与关闭对照，再在同一批 137 条长句上比较 64/120 与“120 + Lua 上限跟随 `max_len`”。不改默认 64，不打开新留出，直到另有冻结。
 3. **T1 语音微调**：[T0 已验收](round12/README.md#t0-训练前调查)，[X-ASR 试训](round12/README.md#t1-小规模本机微调)和 [VoxNexus 试训](round12/README.md#voxnexus-小模型试验)均有混说改善、中文回退。[好未来课堂语音微调](round12/README.md#好未来课堂语音微调)在课堂和自然混说上均退步，不扩大当前配方，保留日用原版。[等步数和词片复核](round12/README.md#等步数复核)已做，组合处理仍未过保护条件；无独立术语集或官方分词器先停。主控保管 `.work/r12-claude/` 下 `t1-csd-r65qm7zz/` 和 `small-asr-7gst77z8/`，2027-01-05 复查。R12 中文分歧和剪枝前加分的 13 条盲听只在重开对应比较时处理。
 4. **R9 独立开关**：在 Windows 真机检查托盘、硬件麦克风和小狼毫联动；Linux 复测常用应用。安装和密钥要求见[语音说明](../voice/README.md)。
 5. **Android 换底座**：CI 正式签名包 → 小米与三星试用 → 国内网络验证模型下载。公共起步词库仍只有 4 条占位音节。

**暂缓**：Google Play 上架由维护者决定何时开始，酷安待核实前置条件，恢复步骤见[应用商店上架](store-release.md)。

**长期**：深蓝词库解码与外部词库导入放在语音词库接入稳定之后，不进入本轮。

## 恢复与消歧门禁

1. 先运行 `git rev-parse --show-toplevel`、`git status --short --branch` 和 `git rev-parse HEAD`，确认当前仓库确为 Rime Flow；`rime-sync` 只作排除项。
2. 以本页为唯一状态入口，再进入[路线图](../ROADMAP.md)、[产品需求](product.md)、[架构](architecture.md)、[验证记录](verification.md)、[语音说明](../voice/README.md)或对应 round 任务书；不要用相邻项目的 README 代替，也不要寻找第二份状态摘要。
3. 需要录音时先读 [`voice/README.md`](../voice/README.md) 确认保存目录 owner、只读边界和允许写入的 sidecar 前缀；用户给出的绝对路径保持原样；扫描只能核对已确认的 owner，不能用扫描结果反推项目归属。不扫描、不修改、不复制私人录音。
4. 每个“通过”保留环境、输入、版本和范围：隔离测试、真实窗口、真实麦克风和长期使用分开。缺证据时写缺证据，不改路线来掩盖。
5. 研究交付卷、`.work/` 目录和其他会话未提交的本地产物都不是 Git 历史或项目完成证据；接收前核对 `SHA256SUMS`、收卷记录、数据边界和人工依据。
6. 本仓库是公开仓库；推送和对外发布需用户单独授权。

## 数据 owner 与边界

- 日常输入法录音由用户配置的保存录音目录持有，本机当前为 `~/.local/share/rime-flow/recordings/`。先读 [`voice/README.md`](../voice/README.md)，再扫描；录音、识别文本、校对结果和 `recordings.tsv` 不进 Git、Bench、云端或其他机器。原始 `recordings.tsv` 与 WAV 只读，任何新 sidecar 只能使用任务允许的 `r10-`/`review-` 前缀和本机任务目录。
- R10-B 任务包不含私人录音，只允许在当前 Linux 工作站由本机执行；R10-A 使用固定源码基线、公开数据和公开语料，不读取个人输入日志或语音录音。R10-B 的确认文本属于私人数据，只保存在本机交付目录，不复制进仓库。
- R10-A 收卷在 `.work/round10/accept/`；R8 收卷在 `.work/round8/accept/`（A、B、C 三个交付包及回执）；`.work/` 已被 Git 忽略，不是 Git 历史或路线入口。

## 已保留的恢复基线

- R8-A 主卷复核：两批合并 P95 未稳定超过自比噪声，结论是不合入 P3；原卷 SHA-256 `78bfce3523389da8f51f4095ea4c612c9a1ba1eff752fdda8a176bee9c53f311`。
- R8-B：edit 桌面默认关闭，安装器、自动测试和 Linux 隔离窗口验证完成，Windows 真窗口待验证；length 不建议改默认 64。
- R8-C：保留 BASE 不合并；librime-lua 全量 GC 约 6 ms/键列作上游线索。
- R9 语音：隔离短句松键到候选 P95 81 ms、常驻约 460 MiB；真实口述准确率尚未证明，语音开关已实现。R12 选型期间保持可回到该路径。
- R10-A v1：保持 `mixed_split` + 万象转换 + 64 默认，不推荐局部候选；引擎证据待 v2；收卷 ZIP SHA-256 `f9497dddaadff95d12d9cc6491763cf5d0a633e59b4140d2304d6ace01958070`。
- R10-B 旧 90 条前缀 SHA-256 `46dccf01189b24bbf07f0f03fb9ac5fffb67844395a9d4083420b0c1e5e52e10`；只有前缀逐字节一致时才复用旧 Astra low 校对。
- Windows 小狼毫安装：部署命令必须直接运行 `WeaselDeployer.exe /deploy`；PowerShell `Start-Process` 传参不是部署。
