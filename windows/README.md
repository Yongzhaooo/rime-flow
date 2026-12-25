# 行云输入法 Windows 版

给小狼毫加上中英混输、错键修正和整句优选，和手机、Linux 版用同一套算法。全部在本机运行，不上传输入内容。

## 安装

1. 安装官方[小狼毫](https://github.com/rime/weasel/releases/latest) 0.18.0 或更新版本，需要 64 位 Windows（暂不支持 ARM）。
2. 把压缩包完整解压，双击“安装.bat”。不需要管理员权限，也不用另装 Python。
3. 切到小狼毫，输入 `bangwocheckyixia`，第一个候选应是“帮我 check 一下”。

安装时会退出并重新启动小狼毫。已有万象拼音时直接使用你的那份，没有时加入自带的 18.4.0。你原有的配置、词库和学习记录都保留，被替换的插件文件备份在 `%LOCALAPPDATA%\rime-flow`。升级时用新包再运行一次“安装.bat”。

如果插件文件被手动改过，或旧版缺少 `mixed-input/installed.tsv` 清单，安装器会指出冲突文件并停止，不会用安装包覆盖它。先核对并另存自己的改动，再移开冲突文件后重试。

想带上个人词表，把 `terms.tsv` 放在“安装.bat”旁边再安装。

## 使用和卸载

小狼毫菜单里可以分别关闭“中英混输”和“整句优选”。小狼毫 0.18.0 之前的版本没有整句优选，其余功能照常。

双击“卸载.bat”移除插件，万象拼音和学习记录保留。

## 许可

插件按 GPL-3.0-or-later 分发，源码在 https://github.com/Yongzhaooo/rime-flow 。包内另有：

- [万象拼音](https://github.com/amzxyz/rime-wanxiang) 18.4.0，CC BY 4.0，未改动
- [chinese-ime-lm](https://github.com/metasequoiaime/chinese-ime-lm) 整句模型，Apache-2.0，训练语料署名在模型文件头
- [cspell-dicts](https://github.com/streetsidesoftware/cspell-dicts) 英文术语，MIT
- [Python](https://www.python.org/) 3.13，PSF License
- [pypinyin](https://github.com/mozillazg/python-pinyin)，MIT

小狼毫不在包内。

## 构建

在 Linux 上运行 `windows/build.sh`，产物是 `.work/windows-out/rime-flow-windows-x64.zip`。
