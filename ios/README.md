# 行云输入法 for iOS

一个 App 加一个系统键盘，内置 Rime、万象词库和本项目的混输插件，不需要另外导入方案。它由固定版本的
[fcitx5-ios](https://github.com/fcitx-contrib/fcitx5-ios) 加一份小补丁构建，和 Android 版共用混输算法、词库和配置。
需要 iOS 16.3 以上。

> **状态：实验版，还没有在 iPhone 上运行过。** App 能完整编译，在模拟器里能启动；引擎、词库和混输插件已在 Mac 上用
> 同版本引擎按 iOS 的方式链接并通过打字测试。键盘界面、内存占用和安装流程还没有验证，见
> [已验证与未验证](#已验证与未验证)。

## 安装

IPA 没有签名，要用自己的 Apple 账号签名安装，推荐 [SideStore](https://github.com/SideStore/SideStore)。免费账号签名
7 天到期，SideStore 可以续签。

1. 从 [GitHub Actions](../.github/workflows/ios.yml) 的 `rime-flow-ios-OS64` 下载并解压，得到 `rime-flow-ios.ipa`，用
   SideStore 安装。
2. 系统“设置 → 通用 → 键盘 → 键盘 → 添加新键盘”，选“行云”。
3. 点进刚添加的键盘，打开“允许完全访问”。免费账号签名的 App 和键盘不能共享文件，键盘要通过本机网络从 App 读取
   设置，iOS 把这也算作完全访问。
4. 在任意输入框长按地球键切到“行云”，输入 `bangwocheckyixia`，按空格应得到“帮我 check 一下”。

以后在 App 里改了设置或文件，点“同步配置”，键盘才会用上新设置。用付费开发者账号签名、带 App Group 时不需要这一步。

## 改词

打完整句后，在空格键上左右滑动，按词移动焦点，再点候选替换，其余部分不变。和 Android 版相同，见
[局部改词](../docs/revision.md)。

## 限制

- **没有语音。** iOS 不允许第三方键盘使用麦克风。可以用系统自带键盘的听写。
- **内存紧。** iOS 键盘超过约 77 MB 会被系统直接结束，表现为键盘闪退回系统键盘。遇到时请反馈机型和系统版本。
- **暂不支持个人词表 `terms.tsv`。** 插件只在同时放有 `english.tsv`、`pinyin.tsv` 的目录里读它，而手机上拿不到内置的
  这两份文件。也不要自己放一份：缺少预处理好的 `segment.bin` 时，词表会多占约 40 MB 内存。
- **学到的词只在键盘里。** 免费账号签名时，App 的“导出数据”不包含键盘学到的词；删除 App 会一起删除。
- **上滑数字**在有拼音未上屏时可能被当成选词。Android 版修过，这里还没有。
- 不含上游的拼音、五笔、日文等其他引擎，它们各是一个独立键盘。

## 隐私

打字、候选和学习都在手机上完成，没有统计或崩溃上报。“完全访问”只用于从本机的 App 同步设置，以及读写剪贴板
（剪贴板监听可以在键盘的剪贴板页关闭）。

## 二次开发说明

行云输入法 iOS 版基于 fcitx5-ios（小企鹅输入法 iOS 版）二次开发，**不是官方版本**。遇到问题请在
[本仓库](https://github.com/Yongzhaooo/rime-flow/issues)反馈，不要打扰原项目。App 的“关于”页有同样的说明。

| 组成 | 用途 | 许可 |
| --- | --- | --- |
| [fcitx5-ios](https://github.com/fcitx-contrib/fcitx5-ios) | 键盘、候选、设置和输入法框架 | GPL-3.0 |
| [librime](https://github.com/rime/librime) 1.17.0 及依赖 | 输入引擎，来自 [fcitx5-prebuilder](https://github.com/fcitx-contrib/fcitx5-prebuilder) 的预编译静态库 | BSD-3-Clause 等 |
| [fcitx5-rime](https://github.com/fcitx/fcitx5-rime) | 连接 Rime 与 Fcitx | LGPL-2.1-or-later、GPL-2.0-or-later |
| 万象拼音、整句模型、英文术语 | 与 Android 版相同，见 [Android 说明](../android/README.md#二次开发说明) | 同左 |
| 本项目的混输插件和补丁 | 中英混输、就地改词 | GPL-3.0-or-later |

组合后的 App 按 [GPL-3.0-or-later](../LICENSE) 分发。

## 改了什么

补丁在 [flow.patch](flow.patch)，键盘的界面和手势没有改动，方便以后跟随上游：

- 名称、图标、应用标识、版本号和“关于”页；链接改用 `rimeflow://`，可以和官方 Fcitx5 iOS 并存；
- 把混输插件静态链接进 App；
- 去掉其他引擎，去掉来自每日构建的英文拼写词典；
- 预先建好 `data/rime/build` 目录，万象的提示和替换数据库放在那里。

不在补丁里、但和其他平台不同的做法：

- **插件是内置的。** iOS 不允许加载外部代码，[linit.c](native/linit.c) 让 Lua 的 `package.loadlib` 按原来的文件名找到
  已经链接进来的插件，Lua 脚本不用改。
- **词库预先部署。** 键盘的内存不够部署，构建时就在 Mac 上用同版本引擎编译好。
- **词表直接映射。** `mixed-query <目录> --pack <文件>` 把英文和拼音词表处理成 `segment.bin`，用内存映射读取，不计入
  键盘的内存上限；结果与解析原词表相同，文件缺失或对不上时退回解析。

## 构建

需要 Apple 芯片的 Mac、Xcode 27.1、带 iOS 目标的 Rust，以及：

```bash
brew install cmake ninja pkgconf gettext librsvg
rustup target add aarch64-apple-ios aarch64-apple-ios-sim

python3 -B ios/build.py app                # 未签名的 IPA，在 .work/ios/out/
python3 -B ios/build.py app --simulator    # 模拟器版
python3 -B ios/build.py smoke              # 在模拟器里启动并截图
```

没有 Xcode 时可以只跑 `python3 -B ios/build.py data`：它生成词库并在 Mac 上用真实引擎检查打字，只需要 Command Line
Tools 和 Rust。改了插件、Lua 或词库后先跑这一步。

上游版本和预编译库的校验值固定在 [source.lock](source.lock)。改补丁时先 `ios/build.py prepare`，在 `.work/ios/src` 里
改完后运行 `ios/build.py patch` 写回。

## 已验证与未验证

2026-12-22，Apple 芯片 Mac，librime 1.17.0 静态链接插件，用户目录为空：

| 项目 | 结果 |
| --- | --- |
| 混输、整句优选、错键修正、选词、退格、学习、个人词表 | [`eval/check_commit.py`](../eval/check_commit.py) 通过 |
| 方向键改词 | 移动焦点、替换一个词、其余不变，通过 |
| `segment.bin` 与原词表对照 | 20,511 条输入，输出逐字节相同 |
| 引擎内存（不含键盘界面） | 250 条短输入约增 36 MB，200 条长句峰值约 48 MB；解析原词表时为 76 MB |
| 引擎按键耗时 | 长句 P95 约 10 ms，P99 约 14 ms，在 Mac 上测得，手机会更慢 |
| App 完整编译 | Xcode 27.3，真机和模拟器版均通过；App、框架和键盘都没有 `dlopen` 引用 |
| App 启动 | iOS 27.3 模拟器，启动 15 秒后仍在运行，只看了主界面 |
| 上游自带测试 | 4 项全部通过 |

还没有验证：键盘界面和在键盘里打字、滑动改词手势、加上界面后的总内存、SideStore 安装和同步配置。
