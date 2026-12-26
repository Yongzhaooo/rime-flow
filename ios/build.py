#!/usr/bin/env python3
"""Build 行云输入法 for iOS: pinned fcitx5-ios + flow.patch + Rime, Wanxiang and the mixed-input plugin.

    ios/build.py data       word lists and deployed dictionaries, checked by typing in the engine
    ios/build.py app        the unsigned IPA (runs `data` first when needed)
    ios/build.py app --simulator, then
    ios/build.py smoke      install that app in a simulator, start it and take a screenshot
    ios/build.py prepare    only the patched source tree, in .work/ios/src
    ios/build.py patch      write the changes made in .work/ios/src back to flow.patch

`data` needs a Mac with Apple silicon, the Command Line Tools and Rust. `app` also needs Xcode 27.1,
the Rust target aarch64-apple-ios (or -ios-sim) and, from Homebrew: cmake ninja pkgconf gettext librsvg.
"""
import argparse
import json
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tarfile
import time
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT / 'tools'))
from bootstrap import digest, fetch  # noqa: E402

WORK = ROOT / '.work/ios'
SRC = WORK / 'src'
DATA = WORK / 'shared'
HOST = WORK / 'mac-prebuilt'
PATCH = HERE / 'flow.patch'
PREBUILT_URL = 'https://github.com/fcitx-contrib/fcitx5-prebuilder/releases/download'
MIN_IOS = '16.3'
IDENTIFIER = 'io.github.yongzhaooo.rimeflow'
APP = 'Fcitx5'  # the name of the bundle and its executable; people see 行云输入法

# Only what a Rime-only build uses, with the patches upstream's scripts/patch.sh applies to each.
SUBMODULES = {
    'deps/AlertToast': [],
    'deps/GRDB': [],
    'deps/ZIPFoundation': ['ZIPFoundation.patch'],
    'deps/swifter': ['swifter.patch'],
    'deps/url-filter': [],
    'engines/fcitx5-rime': ['rime.patch'],
    'fcitx5': ['profile.patch', 'safe-pipe.patch'],
    'fcitx5-keyboard-layouts': [],
    'ios-cmake': ['ios-cmake.patch'],
}

# platform: suffix of the prebuilt libraries, SDK, Rust target, clang target
PLATFORMS = {
    'OS64': ('', 'iphoneos', 'aarch64-apple-ios', f'arm64-apple-ios{MIN_IOS}'),
    'SIMULATORARM64': ('-arm64', 'iphonesimulator', 'aarch64-apple-ios-sim',
                       f'arm64-apple-ios{MIN_IOS}-simulator'),
}

# Typed into the finished data before it goes into the app: keys, first candidate.
TYPING = [
    ('bangwocheckyixia', '帮我 check 一下'),
    ('xiaomingzaigongyuanlipaobu', '小明在公园里跑步'),
    ('womenquchifan', '我们去吃饭'),
]

LUA_FILES = ('split', 'hooks', 'recent', 'rank', 'emoji', 'revise_menu')
LISTS = ('english.tsv', 'pinyin.tsv', 'sentence.model')


def run(*command, **options):
    options.setdefault('check', True)
    return subprocess.run([str(c) for c in command], **options)


def output(*command, **options):
    return run(*command, stdout=subprocess.PIPE, text=True, **options).stdout.strip()


def read_lock(text):
    """The upstream (repository, commit) and {release tag: {file: SHA-256}}."""
    source, prebuilt = None, {}
    for line in text.splitlines():
        fields = line.split('#')[0].split()
        if not fields:
            continue
        if fields[0] == 'source' and len(fields) == 3 and source is None:
            source = tuple(fields[1:])
        elif fields[0] == 'prebuilt' and len(fields) == 4:
            tag, name, sha = fields[1:]
            if name in prebuilt.setdefault(tag, {}):
                raise SystemExit(f'source.lock lists {tag}/{name} twice')
            prebuilt[tag][name] = sha
        else:
            raise SystemExit(f'cannot read this line of source.lock: {line}')
    if source is None:
        raise SystemExit('source.lock names no source')
    return source, prebuilt


def wanted(prebuilt, platform):
    """The locked files for one platform; the device ones carry no suffix."""
    suffix = PLATFORMS[platform][0]
    return {name: sha for name, sha in prebuilt['ios'].items()
            if name.endswith('-arm64.tar.bz2') == bool(suffix)}


def unpack(tag, files, target):
    """Download, check and extract libraries, unless target already holds exactly these."""
    stamp = target / '.source-lock'
    text = ''.join(f'{name} {sha}\n' for name, sha in sorted(files.items()))
    if stamp.is_file() and stamp.read_text() == text:
        return
    archives = [fetch(f'{PREBUILT_URL}/{tag}/{name}', WORK / 'dl' / tag / name, sha)
                for name, sha in sorted(files.items())]
    shutil.rmtree(target, ignore_errors=True)
    target.mkdir(parents=True)
    for archive in archives:
        with tarfile.open(archive) as tar:
            tar.extractall(target, filter='data')
    stamp.write_text(text)


def prepare(source):
    """The pinned upstream tree with flow.patch and upstream's own submodule patches."""
    repository, commit = source
    git = ['git', '-C', SRC]
    # Without a commit, an earlier download stopped halfway; -f replaces what it left behind.
    if not SRC.exists() or (SRC / '.git').exists() and run(
            *git, 'rev-parse', '-q', '--verify', 'HEAD', check=False, stdout=subprocess.DEVNULL).returncode:
        run('git', 'init', '-q', SRC)
        run(*git, 'fetch', '-q', '--depth', '1', repository, commit)
        run(*git, 'checkout', '-q', '-f', '--detach', 'FETCH_HEAD')
    if output(*git, 'rev-parse', 'HEAD') != commit:
        raise SystemExit(f'{SRC} is not at {commit}; move it away and run this again')
    current = tree_patch()
    if not current:
        run(*git, 'apply', '--intent-to-add', PATCH)
    elif current != PATCH.read_bytes():
        raise SystemExit(f'{SRC} has changes that are not in flow.patch: run `ios/build.py patch` '
                         'to keep them, or move the directory away')
    missing = [name for name in SUBMODULES if not (SRC / name / '.git').exists()]
    if missing:
        run(*git, 'submodule', 'update', '-q', '--init', '--recursive', '--depth', '1',
            '--jobs', '8', '--', *missing)
    for name, patches in SUBMODULES.items():
        if patches and not output('git', '-C', SRC / name, 'status', '--porcelain'):
            run(*git, 'apply', f'--directory={name}', *(f'patches/{p}' for p in patches))


def tree_patch():
    # Spelled out so that nobody's git settings change the text that prepare() compares.
    return run('git', '-C', SRC, 'diff', '--ignore-submodules', '--binary', '--full-index',
               '--no-color', '--no-ext-diff', '--src-prefix=a/', '--dst-prefix=b/',
               stdout=subprocess.PIPE).stdout


def write_patch():
    run('git', '-C', SRC, 'add', '-N', 'assets', 'src', 'keyboard', 'uipanel', 'common')
    PATCH.write_bytes(tree_patch())


def plugin(target, kind, *features):
    """Compile the mixed-input plugin as a static library.

    LTO leaves out what the plugin does not use of Rust's standard library. Without it the app takes
    `if #available` checks from there instead of from Apple's runtime, and with them a dlopen call.
    """
    env = {**os.environ, 'IPHONEOS_DEPLOYMENT_TARGET': MIN_IOS}
    run('cargo', 'rustc', '--locked', '--release', '--lib', '--crate-type', 'staticlib',
        '--config', 'profile.release.lto="fat"', *features, '--target', target, '--target-dir', WORK / 'target', cwd=ROOT, env=env)
    library = WORK / 'target' / target / 'release/librime_mixed_input.a'
    if not library.is_file():
        raise SystemExit(f'cargo produced no {kind} plugin at {library}')
    return library


def host_engine(prebuilt):
    """The app's engine as a macOS library, with the plugin linked in the same way."""
    unpack('macos', prebuilt['macos'], HOST)
    library = plugin('aarch64-apple-darwin', 'macOS', '--features', 'static-host')
    out = WORK / 'host'
    out.mkdir(exist_ok=True)
    run('clang', '-O2', '-Wall', '-Wextra', '-c', HERE / 'native/linit.c', '-I', HOST / 'include/lua',
        '-o', out / 'linit.o')
    run('clang++', '-O2', '-dynamiclib', '-o', out / 'librime.dylib', HERE / 'native/host.cc',
        out / 'linit.o', f'-Wl,-force_load,{HOST}/lib/librime.a', f'-L{HOST}/lib',
        *(f'-l{name}' for name in ('leveldb', 'yaml-cpp', 'marisa', 'opencc', 'glog')),
        library, '-llua', '-lqjs',
        *(arg for name in ('JavaScriptCore', 'CoreFoundation', 'AppKit', 'WebKit')
          for arg in ('-framework', name)))
    return out / 'librime.dylib'


def inputs():
    """Every file of this repository that ends up in the data or changes how it is made."""
    return sorted([
        *(ROOT / 'src').glob('*.rs'), ROOT / 'Cargo.lock', ROOT / 'Cargo.toml',
        *(ROOT / f'lua/mixed_{name}.lua' for name in LUA_FILES),
        ROOT / 'data/mixed_birds.dict.yaml', ROOT / 'data/segment.params', ROOT / 'data/tech_names.txt',
        *(ROOT / 'android/fcitx5/rime').glob('*.yaml'),
        *(ROOT / 'tools').glob('b*.py'),
        *(HERE / 'native').iterdir(), HERE / 'source.lock', Path(__file__).resolve(),
    ])


def assemble(wanxiang, lists, target):
    """The shared Rime directory of the app, before deployment."""
    shutil.rmtree(target, ignore_errors=True)
    # Nine-key schemas are not offered on this keyboard.
    shutil.copytree(wanxiang, target, ignore=shutil.ignore_patterns('*_t9*.yaml', 'custom_phrase.txt'))
    (target / 'mixed-input').mkdir()
    for path in [*(lists / name for name in LISTS), ROOT / 'data/segment.params']:
        shutil.copy(path, target / 'mixed-input')
    for name in LUA_FILES:
        shutil.copy(ROOT / f'lua/mixed_{name}.lua', target / 'lua')
    # Named one by one: a missing file must stop the build, not fall back to Wanxiang's own copy.
    # Both phones use the same configuration.
    shutil.copy(ROOT / 'data/mixed_birds.dict.yaml', target)
    for name in ('default.custom', 'wanxiang.custom', 'custom_phrase.dict'):
        shutil.copy(ROOT / f'android/fcitx5/rime/{name}.yaml', target)


def engine_task(engine, task):
    """Run deploy() or type_check() in its own process: librime can be set up only once."""
    run(sys.executable, '-B', Path(__file__).resolve(), 'engine', engine, task)


def deploy(engine):
    """Compile the dictionaries. The keyboard has too little memory to do it on the phone."""
    from revision_rime import Rime
    user = WORK / 'deploy'
    shutil.rmtree(user, ignore_errors=True)
    user.mkdir()
    rime = Rime(engine, user, DATA, log_level=1, log_dir=user)
    rime.deploy()
    rime.finalize()
    build = DATA / 'build'
    build.mkdir()
    for path in (user / 'build').iterdir():
        if path.is_file():
            shutil.copy(path, build)


def type_check(engine):
    """Type like the keyboard does: an empty user directory and no deployment."""
    from revision_rime import Rime
    user = WORK / 'typing'
    shutil.rmtree(user, ignore_errors=True)
    (user / 'build').mkdir(parents=True)
    # The schema names an optional grammar that is not shipped; every key would log that.
    rime = Rime(engine, user, DATA, log_level=3, log_dir=user)
    session = rime.session()
    wrong = []
    for keys, expected in TYPING:
        for key in keys:
            rime.key(session, key)
        first = rime.candidates(session, 1)
        print(f'{keys} -> {first}')
        if first != [expected]:
            wrong.append(f'{keys}: expected {expected}, got {first}')
        rime.clear(session)
    rime.finalize()
    if wrong:
        raise SystemExit('\n'.join(['the engine does not type as expected', *wrong]))
    if any((user / 'build').glob('*.table.bin')):
        raise SystemExit('the engine compiled dictionaries again instead of using the shipped ones')


def data(prebuilt, force=False):
    stamp = WORK / 'shared.stamp'
    state = ''.join(f'{digest(path)}  {path.relative_to(ROOT)}\n' for path in inputs())
    if not force and stamp.is_file() and stamp.read_text() == state and DATA.is_dir():
        print(f'kept {DATA}')
        return
    stamp.unlink(missing_ok=True)
    # Downloads are checked against the hashes in bootstrap.py.
    run(sys.executable, '-B', ROOT / 'tools/bootstrap.py', '--work-dir', WORK / 'data',
        '--data-dir', WORK / 'words', '--force')
    assemble(WORK / 'data/wanxiang-src', WORK / 'words', DATA)
    # The word lists ready to be mapped, which keeps them out of the keyboard's memory limit.
    run('cargo', 'run', '--locked', '--release', '--target-dir', WORK / 'target', '--',
        DATA / 'mixed-input', '--pack', DATA / 'mixed-input/segment.bin', cwd=ROOT)
    engine = host_engine(prebuilt)
    engine_task(engine, 'deploy')
    engine_task(engine, 'type')
    stamp.write_text(state)


def version():
    """Three numbers from the last tag, and the commit count that makes every build newer."""
    tag = output('git', '-C', ROOT, 'describe', '--tags', '--abbrev=0', '--match', 'v[0-9]*',
                 check=False, stderr=subprocess.DEVNULL)
    return plain_version(tag), output('git', '-C', ROOT, 'rev-list', '--count', 'HEAD')


def plain_version(tag):
    """Apple accepts nothing but numbers, so v0.3.0-rc1 becomes 0.3.0."""
    numbers = tag.lstrip('v').split('-')[0].split('.')
    if not all(n.isdigit() for n in numbers):
        return '0.0.0'
    return '.'.join((numbers + ['0', '0'])[:3])


def app(source, prebuilt, platform):
    _, sdk, rust, clang = PLATFORMS[platform]
    if run('xcrun', '--sdk', sdk, '--show-sdk-path', check=False, stdout=subprocess.DEVNULL,
           stderr=subprocess.DEVNULL).returncode:
        raise SystemExit(f'no {sdk} SDK: install Xcode 27.1 and select it with xcode-select')
    prepare(source)
    data(prebuilt)

    build = SRC / 'build' / platform
    usr = build / 'usr'
    unpack('ios', wanted(prebuilt, platform), usr)
    shutil.copy(plugin(rust, platform), usr / 'lib/librime_mixed_input.a')
    run('xcrun', '--sdk', sdk, 'clang', '-target', clang, '-O2', '-Wall', '-Wextra', '-c',
        HERE / 'native/linit.c', '-I', usr / 'include/lua', '-o', usr / 'lib/rime_flow_linit.o')
    shared = usr / 'share/rime-data'
    shutil.rmtree(shared, ignore_errors=True)
    shutil.copytree(DATA, shared)
    # CMake only ever adds to the bundle, so a file dropped from the data would stay.
    for bundle in (f'{APP}.app', 'Rime.app'):
        shutil.rmtree(build / 'src' / bundle, ignore_errors=True)

    # Upstream's scripts ask for `python`, which macOS does not have.
    shim = WORK / 'bin'
    shim.mkdir(exist_ok=True)
    (shim / 'python').unlink(missing_ok=True)
    (shim / 'python').symlink_to(sys.executable)
    env = {**os.environ, 'PATH': f'{shim}{os.pathsep}{os.environ["PATH"]}'}
    name, number = version()
    run('cmake', '-B', build, '-G', 'Ninja', f'-DPLATFORM={platform}', '-DCMAKE_BUILD_TYPE=Release',
        '-DCHINESE_ADDONS=OFF', '-DHALLELUJAH=OFF', '-DMOZC=OFF',
        f'-DFLOW_VERSION={name}', f'-DFLOW_BUILD={number}', cwd=SRC, env=env)
    run('cmake', '--build', build, cwd=SRC, env=env)
    if platform != 'OS64':
        run('zsh', 'scripts/code-sign.sh', platform, cwd=SRC)

    bundle = build / 'src' / f'{APP}.app'
    problems = check_bundle(bundle)
    if problems:
        raise SystemExit('\n'.join(['the app is not complete:', *problems]))
    out = WORK / 'out'
    out.mkdir(exist_ok=True)
    if platform != 'OS64':
        print(f'built {bundle}')
        return
    ipa = out / 'rime-flow-ios.ipa'
    pack_ipa(bundle, ipa)
    line = f'{digest(ipa)}  {ipa.name}\n'
    (out / f'{ipa.name}.sha256').write_text(line)
    print(line, end='')


def newest_iphone(listing):
    """The first iPhone of the newest iOS in `simctl list devices available -j`."""
    def number(runtime):
        return [int(n) for n in runtime.split('iOS-')[1].split('-')]

    devices = json.loads(listing)['devices']
    # Some devices bring a runtime of their own, such as iOS-iPhone19-...; only plain versions compare.
    plain = [r for r in devices if re.search(r'\.iOS-\d+(-\d+)*$', r)]
    for runtime in sorted(plain, key=number, reverse=True):
        for device in devices[runtime]:
            if device['name'].startswith('iPhone'):
                return device['udid']
    raise SystemExit('no iPhone simulator: add an iOS platform in Xcode, Settings, Components')


def smoke():
    """The app starts and is still running after a while. Says nothing about the keyboard."""
    simctl = ['xcrun', 'simctl']
    phone = newest_iphone(output(*simctl, 'list', 'devices', 'available', '-j'))
    run(*simctl, 'bootstatus', phone, '-b')
    run(*simctl, 'install', phone, SRC / f'build/SIMULATORARM64/src/{APP}.app')
    pid = int(output(*simctl, 'launch', phone, IDENTIFIER).split()[-1])
    time.sleep(15)
    out = WORK / 'out'
    out.mkdir(exist_ok=True)
    run(*simctl, 'io', phone, 'screenshot', out / 'simulator.png')
    try:
        os.kill(pid, 0)  # a simulated app is a process of this Mac
    except ProcessLookupError:
        raise SystemExit('the app stopped by itself') from None


def check_bundle(bundle):
    """What would only show on a phone: missing data, an unlinked plugin, a forbidden call."""
    problems = []
    keyboard = bundle / 'PlugIns/Rime.appex'
    shared = keyboard / 'share/rime-data'
    for name in ('build/default.yaml', 'build/wanxiang.schema.yaml', 'build/wanxiang.table.bin',
                 'build/wanxiang.prism.bin', 'lua/mixed_split.lua', 'mixed-input/segment.bin',
                 'mixed-input/sentence.model'):
        if not (shared / name).is_file():
            problems.append(f'missing {name} in the keyboard')
    extensions = sorted(path.name for path in (bundle / 'PlugIns').glob('*'))
    if extensions != ['Rime.appex']:
        problems.append(f'expected only Rime.appex, found {extensions}')
    runtime = bundle / 'Frameworks/FcitxRuntime.framework/FcitxRuntime'
    for path in (bundle / APP, runtime, keyboard / 'Rime'):
        if not path.is_file():
            problems.append(f'missing {path.relative_to(bundle)}')
        elif '_dlopen' in output('nm', '-u', path).split():
            # Code cannot be loaded at run time on iOS, and Apple's review looks for this.
            problems.append(f'{path.relative_to(bundle)} calls dlopen')
    if runtime.is_file() and b'only the built-in plugin can be loaded' not in runtime.read_bytes():
        problems.append('the mixed-input plugin is not linked into FcitxRuntime')
    for path in (bundle / 'Info.plist', keyboard / 'Info.plist'):
        if not path.is_file():
            problems.append(f'missing {path.relative_to(bundle)}')
            continue
        identifier = plistlib.loads(path.read_bytes()).get('CFBundleIdentifier', '')
        if not identifier.startswith(IDENTIFIER):
            problems.append(f'{path.relative_to(bundle)} has the identifier {identifier!r}')
    return problems


def pack_ipa(bundle, ipa):
    """An IPA is a zip with the app under Payload/."""
    temporary = ipa.with_name(ipa.name + '.part')
    with zipfile.ZipFile(temporary, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for path in sorted(bundle.rglob('*')):
            if path.is_file():
                archive.write(path, Path('Payload') / bundle.name / path.relative_to(bundle))
    os.replace(temporary, ipa)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('prepare')
    commands.add_parser('patch')
    commands.add_parser('data').add_argument('--force', action='store_true')
    commands.add_parser('app').add_argument('--simulator', action='store_true')
    commands.add_parser('smoke')
    internal = commands.add_parser('engine')
    internal.add_argument('library')
    internal.add_argument('task', choices=['deploy', 'type'])
    args = parser.parse_args()

    WORK.mkdir(parents=True, exist_ok=True)
    source, prebuilt = read_lock((HERE / 'source.lock').read_text())
    if args.command == 'prepare':
        prepare(source)
    elif args.command == 'patch':
        write_patch()
    elif args.command == 'data':
        data(prebuilt, args.force)
    elif args.command == 'app':
        app(source, prebuilt, 'SIMULATORARM64' if args.simulator else 'OS64')
    elif args.command == 'smoke':
        smoke()
    else:
        sys.path.insert(0, str(ROOT / 'eval'))
        {'deploy': deploy, 'type': type_check}[args.task](args.library)


if __name__ == '__main__':
    main()
