"""Install Rime Flow into Weasel for the current user, or take it out again.

    python setup.py install|uninstall

Runs from the unpacked Windows package (see build.sh), next to a copy of the files that
tools/install.py installs. Stops Weasel, adds Wanxiang when the user has none, runs the
installer, redeploys and starts Weasel again. No administrator rights are needed.
"""
import contextlib
import io
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import winreg
from pathlib import Path

APP = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(APP / 'tools'), str(APP / 'site')]
import install as plugin  # noqa: E402

WEASEL_URL = 'https://github.com/rime/weasel/releases/latest'
PERSONAL = ('terms.tsv', 'mixed_terms.dict.yaml')


def registry(root, path, name):
    for view in (winreg.KEY_WOW64_32KEY, winreg.KEY_WOW64_64KEY):
        with contextlib.suppress(OSError), winreg.OpenKey(root, path, 0, winreg.KEY_READ | view) as key:
            value = winreg.QueryValueEx(key, name)[0]
            if value:
                return value
    return None


def find_weasel():
    root = registry(winreg.HKEY_LOCAL_MACHINE, r'Software\Rime\Weasel', 'WeaselRoot')
    if not root or not (Path(root) / 'rime.dll').is_file():
        raise SystemExit(f'没有找到小狼毫。请先安装 0.18.0 或更新的版本，再重新运行：\n  {WEASEL_URL}')
    data = (Path(root) / 'rime.dll').read_bytes()
    machine = struct.unpack_from('<H', data, struct.unpack_from('<I', data, 0x3C)[0] + 4)[0]
    if machine != 0x8664:
        raise SystemExit('目前只支持 64 位 x86 Windows 上的小狼毫，没有改动任何文件。')
    return Path(root), b'max_sentences' in data


def user_dir():
    custom = registry(winreg.HKEY_CURRENT_USER, r'Software\Rime\Weasel', 'RimeUserDir')
    return Path(os.path.expandvars(custom)) if custom else Path(os.environ['APPDATA']) / 'Rime'


def running():
    listed = subprocess.run(['tasklist', '/FI', 'IMAGENAME eq WeaselServer.exe', '/NH'], capture_output=True)
    return b'weaselserver.exe' in listed.stdout.lower()


def stop(weasel):
    if not running():
        return
    subprocess.run([str(weasel / 'WeaselServer.exe'), '/quit'], timeout=30)
    for _ in range(50):
        if not running():
            return
        time.sleep(0.2)
    raise SystemExit('小狼毫没有退出。请在托盘图标上选择“退出算法服务”，再重新运行。没有改动任何文件。')


def start(weasel):
    subprocess.Popen([str(weasel / 'WeaselServer.exe')], close_fds=True,
                     creationflags=subprocess.DETACHED_PROCESS | subprocess.CREATE_NEW_PROCESS_GROUP)


def deploy(weasel, user, expected):
    schema = user / 'build/wanxiang.schema.yaml'
    subprocess.run([str(weasel / 'WeaselDeployer.exe'), '/deploy'], timeout=600)
    text = schema.read_text(encoding='utf-8') if schema.is_file() else ''
    if ('mixed_hooks' in text) != expected:
        raise SystemExit('文件已经改好，但部署没有完成。请在小狼毫菜单里选择“重新部署”。')


def add_wanxiang(user):
    """Copy the bundled Wanxiang, keeping every file the user already has.

    A copy cut short is finished by the next run: a file gets its name only when complete, and
    the schema, whose presence means that Wanxiang is there, comes last.
    """
    kept = []
    source = APP / 'wanxiang'
    schema = source / 'wanxiang.schema.yaml'
    for path in sorted((p for p in source.rglob('*') if p.is_file()), key=lambda p: (p == schema, p)):
        target = user / path.relative_to(source)
        if target.exists():
            kept.append(str(path.relative_to(source)))
            continue
        target.parent.mkdir(parents=True, exist_ok=True)
        part = target.with_name(target.name + '.rime-flow-part')
        try:
            shutil.copyfile(path, part)
            os.replace(part, target)
        finally:
            part.unlink(missing_ok=True)
    print('已加入万象拼音方案。' + (f'保留了你原有的 {", ".join(kept)}。' if kept else ''))


def back_up(user):
    folder = Path(os.environ['LOCALAPPDATA']) / 'rime-flow' / time.strftime('backup-%Y%m%d-%H%M%S')
    names = [plugin.CUSTOM, plugin.MANIFEST, f'{plugin.NAME}.dict.yaml', 'mixed-input/terms.tsv', *plugin.plan(None)]
    for name in names:
        if (user / name).is_file():
            (folder / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(user / name, folder / name)
    if folder.exists():
        print(f'原来的插件和配置已备份到 {folder}')


def add_plugin(user, terms):
    # Files copied in by hand are not on the installer's list. They are backed up by now, so
    # they are replaced one by one; personal lists never are.
    for _ in range(len(plugin.plan(terms)) + 1):
        try:
            # Its advice to redeploy is for people who run it by hand.
            with contextlib.redirect_stdout(io.StringIO()):
                return plugin.install(user, terms)
        except SystemExit as error:
            found = re.fullmatch(r'Unmanaged or edited (.+), no files changed', str(error))
            if not found or found[1].endswith(PERSONAL):
                raise
            (user / found[1]).unlink()
    raise SystemExit('安装没有完成，原文件在上面的备份目录里。')


def main():
    action = sys.argv[1] if len(sys.argv) == 2 else ''
    if action not in ('install', 'uninstall'):
        raise SystemExit(__doc__)
    weasel, sentences = find_weasel()
    user = user_dir()
    if action == 'uninstall' and not user.is_dir():
        raise SystemExit(f'{user} 不存在，没有可以卸载的内容。')
    stop(weasel)
    try:
        if action == 'install':
            user.mkdir(parents=True, exist_ok=True)
            back_up(user)
            if not (user / 'wanxiang.schema.yaml').is_file():
                add_wanxiang(user)
            terms = APP.parent / 'terms.tsv'
            add_plugin(user, terms if terms.is_file() else None)
        else:
            back_up(user)
            with contextlib.redirect_stdout(io.StringIO()):
                failed = plugin.uninstall(user)
            if failed:
                raise SystemExit('有文件没能移除，原因见上面的提示。请稍后再运行一次。')
        print('正在部署，第一次可能要一两分钟……', flush=True)
        deploy(weasel, user, action == 'install')
    finally:
        start(weasel)
    if action == 'uninstall':
        print('已卸载行云输入法插件，万象方案、词库和学习记录都保留。')
        return
    print('安装完成。切到小狼毫，输入 bangwocheckyixia，第一个候选应是“帮我 check 一下”。')
    if not sentences:
        print(f'你的小狼毫版本较旧，整句优选不会生效。升级到 0.18.0 或更新版本后即可使用：\n  {WEASEL_URL}')
    custom = plugin.read(user / 'default.custom.yaml')
    if 'schema_list' in custom and not re.search(r'schema:\s*wanxiang\s*[}\n]', custom + '\n'):
        print('你的方案列表里还没有万象拼音：请在小狼毫菜单的“输入法设定”里勾选它。')


if __name__ == '__main__':
    with contextlib.suppress(AttributeError, io.UnsupportedOperation):
        sys.stdout.reconfigure(errors='replace')
    main()
