# 构建、安装与个人词表

[回到首页](../README.md) · [局部改词](revision.md) · [验证记录](verification.md)

本页介绍桌面端。手机请看 [Android 首装和升级](../android/README.md)，已有数据的手机不要运行首次安装脚本。

## 准备公开数据

以下命令在仓库根目录运行，需要 Python 3.10+ 和 `pypinyin`。首次准备要联网取得固定的公开词表，之后使用全程离线。

词表由两份公开资料生成，放在 Git 忽略的 `private/`：[万象拼音](https://github.com/amzxyz/rime-wanxiang) 18.4.0 的 `dicts/`（CC BY 4.0），以及 [cspell-dicts](https://github.com/streetsidesoftware/cspell-dicts) 中 software-terms 的文本词表（MIT）。

```bash
python3 -B tools/bootstrap.py
python3 -m pip install pypinyin==0.55.0 psutil
cargo build --locked --release
python3 -B examples/check.py
```

`tools/bootstrap.py` 会校验下载文件的 SHA-256，生成 `private/english.tsv`（73,903 词）和 `private/pinyin.tsv`（105,295 个音节键）。已经下载过时可加 `--wanxiang-dir`、`--wanxiang-zip` 或 `--cspell-dir` 复用本地文件；要跑完整引擎评估，可加 `--with-grammar` 取得万象 LTS 语法模型。

Windows PowerShell 使用同样的命令，把 `python3` 换成 `py -3`，产物为 `target\release\mixed-query.exe`。最后一条命令输出切分检查结果；方括号里是交给万象转换的拼音。要验证真实引擎的上屏，在 `.work/env/stock` 部署隔离的万象副本，目标目录必须尚不存在，已有副本时跳过第一条命令。

```bash
python3 -B eval/env.py --src <万象目录> --gram .work/wanxiang-lts-zh-hans.gram
python3 -B eval/check_commit.py --lib /usr/lib/librime.so --shared /usr/share/rime-data --env .work/env/stock
```

不想自己编译的 Windows 用户直接用[安装包](../windows/README.md)。`windows/build.sh` 在 Linux 上交叉编译插件并打包，`windows/check.py` 用小狼毫自带的引擎检查已安装的目录。

改动提交前运行 `tools/check.sh`，CI 用同一个脚本，另外在 Windows 上用小狼毫自带的引擎跑 `eval/check_commit.py`。发布时先写好 `docs/releases/<标签>.md` 并推送主分支，在 Actions 里手动运行一次 Release 演练，再推送 `v*` 标签；检查和两个安装包全部通过后才会创建 Release。

Windows 未传 `--lib` 时 `eval/check_commit.py` 默认使用 `C:\Program Files\Rime\weasel-0.17.4\rime.dll`。

## Linux 与 Fcitx5

Fcitx5 使用系统 Lua 5.5 的 librime-lua 时，在仓库根目录运行 `cargo build --locked --release --features lua55`。准备上面的两张词表和 Python 依赖后，用 `python3 -B tools/install.py install <万象用户目录副本>` 安装，重新部署并重启前端。检查 `bangwocheckyixia` 能否一次提交“帮我 check 一下”。用 `uninstall` 撤回并重新部署。不要把此 `.so` 装到链接 Lua 5.4 的宿主；`eval/revision_native` 是独立的研究用构建。

在没有自定义补丁的原版万象副本上运行上屏回归，按发行版调整引擎和数据路径：

```bash
python3 -B eval/check_commit.py --lib /usr/lib/librime.so --shared /usr/share/rime-data --env .work/env/stock
```

## 可选的方向键改词和近期学习

更新插件后，在隔离副本的 `wanxiang.custom.yaml` 现有 `patch:` 下添加需要的行，重新部署。两项可独立使用，删掉相应行并重新部署即可恢复默认行为。

```yaml
  mixed_input/revise_arrows: word
  mixed_input/recent: true
  mixed_input/recent_file: false
```

[方向键按词移动](r4-edit.md)会改变原先逐字母移动的操作。[近期学习](r4-learn.md)默认关闭，开启后默认只在内存中生效。以前只写了 `recent: true` 的用户，升级后不再读写旧的 `recent.tsv`，旧文件保留。显式配置 `recent_file: true` 仍会写明文。按来源导入或撤销个人词表见[词表迁移工具](r4-learn.md#词表迁移工具)。

## 本地个性化

从中文 Markdown 正文收集常用英文术语，见[从笔记补词](r5.md#从笔记补词)。想在选词时一并修改邻词，见[跨词候选](r5.md#在长句中改相邻两个词)。

在 `private/glossary.txt` 中每行写一个词，生成待审核词表：

```powershell
python -B tools/prepare.py --terms private/glossary.txt --out private/review.tsv
```

检查词、拼音和权重后另存为 `private/terms.tsv`，安装时用 `--terms` 传入。没有个人词表时可省略 `--terms private/terms.tsv`。英文名由插件读取，语音和键盘共用同一份词表：普通英文按原样拼写，带符号、空格或多词的显示名（如 `C++`、`Claude Code`、`VS Code`、`path/to`）用显式的小写字母代码匹配输入；中文词会生成独立的 Rime 词典包 `mixed_terms.dict.yaml`，最多支持 8 个汉字，在纯中文输入里同样有效。

`tools/prepare.py` 可组合、重复指定以下参数，文件编码为 UTF-8，命令不会覆盖已有文件。

| 参数 | 输入和处理 |
|---|---|
| `--terms` | 每行一个术语，可用 Tab 追加分音节全拼和正整数权重。缺读音时自动标注，请复核多音字。|
| `--notes` | 从指定 Markdown 文件中收集同一文件内至少出现两次的单反引号英文标识符。可能含非术语或私密内容。|
| `--dict` | 读取带 `...` 头部分隔符的 Rime 文本词典，列序为词、空格分隔读音、整数权重。可接 [mspinyin-to-rime-sync](https://github.com/Yongzhaooo/mspinyin-to-rime-sync) 转出的已审核词典。|
| `--ih` | 读取微软拼音 IH 的已解码 CSV，要求 `word,timestamp_raw,input_count`。同词取最新记录。不会直接解析微软的 `.dat`。|
| `--userdb` | 读取万象同步的文本快照。非正计数按删除处理，同词不从其他输入复活。|

`tools/prepare.py` 从笔记生成候选时最多 2000 行，保留 2 到 4 个汉字的词、4 到 24 个字母的英文名，以及 `GPU` 这类含大写的三字母名；安装器也接受 5 到 8 个汉字的既有词条，以及用合法小写代码写的符号或多词英文显示名。大小写冲突时取权重较高的写法，删除记录不区分大小写。该工具不脱敏，原始资料、复核清单与词表都不应提交。

`tools/profile_terms.py` 可在新建的隔离副本里预览、导入、按词撤销和恢复。先用 `python -B eval/personal_demo.py --policy common` 体验合成词的完整流程。这个工具只用于试验副本。

## 安装与卸载

目前只建议在万象用户目录的副本上试用。`examples/terms.tsv` 是显式导入的示例，不是自动安装的公共起步词库。用它可以验证 README 里的 `herdr`、`VS Code`、`Claude Code`、`C++` 和大模型示例。没有个人词表可以省略 `--terms`；已有个人词表时，不要用示例覆盖它。

```bash
python3 -B tools/install.py install <万象用户目录副本> --terms examples/terms.tsv
python3 -B tools/install.py uninstall <万象用户目录副本>
```

安装器在 `wanxiang.custom.yaml` 末尾写入带标记的配置，用 `mixed-input/installed.tsv` 记录插件文件的哈希。升级时重跑 `install`，省略 `--terms` 可保留已装的个人词表。文件被改过或缺少清单时，先核对并另存冲突文件，再移开它们重试。不要只替换 DLL 或删除 Lua。安装、升级和卸载后都要重新部署 Rime。

插件安装或升级写入失败时，安装器会撤回本次更改。若恢复也失败，保留提示中的恢复目录，先核对原文件再重试。这不包括断电、强制结束进程、添加万象或之后的宿主部署。

安装时传入的词表若有错误行、不是 UTF-8 或超出容量，安装器报出行号和原因后退出，不改任何文件。安装后手改 `mixed-input/terms.tsv` 出错时，插件跳过错误行；整份读不了或超出容量时忽略整份词表，基础混输仍可用。用下面的只读命令检查文件和各行是否符合安装格式，改好或恢复原文件后重启小狼毫即可。手改词表中的中文行只有重新 `install --terms` 才会进入词典包。

```powershell
python -B tools/install.py check <Rime 用户目录>
```

卸载移除标记块及内容未改动的插件文件，保留修改过的词表和学习记录。遇到文件占用时，退出小狼毫后重试。只想关闭改词或长句优化，可在方案补丁中分别设置 `mixed_input/revise: false` 或 `mixed_input/defer: false`。

方案菜单里的“中英混输关”和万象自带的“英文关”都会停用混输候选。英文选择计数默认只留在内存。旧配置 `mixed_input/remember: true` 会把英文词和正负计数写入未加密的 `mixed-input/learned.tsv`；不希望落盘时移除此项并重新部署，原文件不会自动删除。

如果万象记住了一次误选的整句中文，再打相同的字母，高亮那条误选的中文，确认要让万象忘记它再按 **Ctrl+Delete**。此操作会修改万象用户词典，插件的撤销功能无法恢复它。验证条件见[学习实验](../eval/r3_personal_README.md)。

## 使用限制

- 自动混输只处理 64 个以内小写字母组成的全拼输入串，中间有标点、数字或双拼时不介入。
- 英文词本身也是合法拼音时仍会判错，例如 `womenyongrustzhongxiele` 的首选是“我们涌入身体中邪了”，正确切分排在第二。
- 英文大小写按公共词表决定，`Pod` 会写成 `pod`。把习惯写法加入个人词表可以改正。
- 拼音打错一键时，仍可能把中文误读成英文。[拼音错键修正](r3-typo.md)随安装默认开启，打错一个键的整句约能修对四成。
- 默认情况下，整句改词要求候选覆盖全部输入且光标在末尾。可选的[局部重切](r3-edit.md)支持处理未读完的尾部。焦点候选会显示完整句子，长句的候选窗宽度还需实测。

## 万象的显示开关

万象原本在候选词显示时用 `Ctrl+A`、`Ctrl+S`、`Ctrl+E`、`Ctrl+T`、`Ctrl+G` 切换候选注音、输入码声调、中英翻译、快捷提示和字符集，容易和“全选”“保存”混在一起误触。安装脚本把这五个键关掉，开关仍可从输入法菜单修改。想保留某个键，在 `wanxiang.custom.yaml` 里写自己的 `key_binder/bindings/+`，安装脚本就不再写这一项。

## 整句优选和错键修正

`tools/bootstrap.py` 另外下载 8.4 MB 的整句模型到 `private/sentence.model`。librime 1.17 起可以一次给出多个整句（`translator/max_sentences`），[mixed_rank.lua](../lua/mixed_rank.lua) 用模型从中挑最通顺的一句，每次最多保留三句。词库里有的整词和用户学过的词不参与重排。`data/segment.params` 打开中文错键修正，修正后的句子与原句一起比较，难分高下时保留原样输入的那句。

输入法菜单的“整句优选”可以随时关掉重排。更早的 librime 会忽略多整句设置，只剩错键修正生效。手机不带万象语法模型。电脑上已有的可以保留，打错键时还能再准一些，数据见[选型与测量](sentence-model.md)。
