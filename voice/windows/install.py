"""Install Rime Flow speech input on Windows for the current user. No administrator rights needed.

    python -B -X utf8 voice/windows/install.py install [--toolchain NAME] [--model-archive FILE]
    python -B -X utf8 voice/windows/install.py check
    python -B -X utf8 voice/windows/install.py uninstall [--remove-model]

`install` builds the core and the Windows frontend with cargo, copies them with the speech
library's DLLs to %LOCALAPPDATA%\\rime-flow\\voice, downloads and verifies the model once, starts
the frontend with Windows and starts it now. Settings live in %APPDATA%\\rime-flow\\voice.ini.
"""
import argparse, hashlib, os, pathlib, shutil, subprocess, sys, tarfile, tempfile, time, urllib.request, winreg

MODEL = 'sherpa-onnx-x-asr-480ms-streaming-zipformer-transducer-zh-en-punct-int8-2026-06-05'
MODEL_SHA256 = 'fa5f63d618e5a01526e275a358bb7772e403f84808a4769fba52cffd8160bf74'  # as in fetch_model.sh
MODEL_URL = f'https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/{MODEL}.tar.bz2'
MODEL_FILES = ('encoder', 'decoder', 'joiner', 'tokens.txt', 'bpe.model', 'README.md')

HERE = pathlib.Path(__file__).resolve().parent
LOCAL = pathlib.Path(os.environ['LOCALAPPDATA']) / 'rime-flow'
BIN = LOCAL / 'voice'
MODEL_DIR = LOCAL / 'voice-model'
FRONTEND = 'rime-flow-voice-win.exe'
CORE = 'rime-flow-voice.exe'
# The core links the speech library's C API; onnxruntime loads its provider library itself.
DLLS = ('sherpa-onnx-c-api.dll', 'onnxruntime.dll', 'onnxruntime_providers_shared.dll')
RUN_KEY = r'Software\Microsoft\Windows\CurrentVersion\Run'
RUN_NAME = 'RimeFlowVoice'


def build(toolchain):
    cargo = ['cargo'] + ([f'+{toolchain}'] if toolchain else [])
    outputs = {}
    for crate in ('core', 'windows'):
        directory = HERE.parent / crate
        subprocess.run(cargo + ['build', '--release', '--locked'], cwd=directory, check=True)
        outputs[crate] = directory / 'target' / 'release'
    return outputs


def stop_frontend():
    # The running program holds its files; the core ends when its stdin closes.
    for name in (FRONTEND, CORE):
        subprocess.run(['taskkill', '/F', '/IM', name], capture_output=True)
    time.sleep(0.5)


def copy_programs(outputs):
    BIN.mkdir(parents=True, exist_ok=True)
    files = [outputs['core'] / CORE, outputs['windows'] / FRONTEND]
    files += [outputs['core'] / dll for dll in DLLS]
    missing = [str(f) for f in files if not f.is_file()]
    if missing:
        sys.exit('missing build output: ' + ', '.join(missing))
    for source in files:
        shutil.copy2(source, BIN / source.name)


def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as f:
        for block in iter(lambda: f.read(1 << 20), b''):
            digest.update(block)
    return digest.hexdigest()


def fetch_model(archive):
    if MODEL_DIR.exists():
        print(f'model already present: {MODEL_DIR}')
        return
    with tempfile.TemporaryDirectory() as work:
        if archive is None:
            archive = pathlib.Path(work) / 'model.tar.bz2'
            print(f'downloading {MODEL_URL} (134 MB)')
            urllib.request.urlretrieve(MODEL_URL, archive)
        if sha256(archive) != MODEL_SHA256:
            sys.exit(f'checksum mismatch: {archive}')
        staging = pathlib.Path(work) / 'model'
        staging.mkdir()
        with tarfile.open(archive, 'r:bz2') as tar:
            for member in tar.getmembers():
                name = pathlib.PurePosixPath(member.name)
                if member.isfile() and len(name.parts) == 2 and name.parts[0] == MODEL and name.name.startswith(MODEL_FILES):
                    with tar.extractfile(member) as source, open(staging / name.name, 'wb') as target:
                        shutil.copyfileobj(source, target)
        # Renamed only when complete, so a broken download never looks installed. The temporary
        # directory may be on another drive, where a move is a copy that can stop half way.
        part = MODEL_DIR.with_name(MODEL_DIR.name + '.part')
        shutil.rmtree(part, ignore_errors=True)
        part.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(staging), part)
        os.replace(part, MODEL_DIR)
    print(f'model ready: {MODEL_DIR}')


def set_autostart(enabled):
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY, 0, winreg.KEY_SET_VALUE | winreg.KEY_QUERY_VALUE) as key:
        if enabled:
            winreg.SetValueEx(key, RUN_NAME, 0, winreg.REG_SZ, f'"{BIN / FRONTEND}"')
        else:
            try:
                winreg.DeleteValue(key, RUN_NAME)
            except FileNotFoundError:
                pass


def autostart():
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY) as key:
            return winreg.QueryValueEx(key, RUN_NAME)[0]
    except FileNotFoundError:
        return None


def running(name):
    listed = subprocess.run(['tasklist', '/FI', f'IMAGENAME eq {name}', '/NH'], capture_output=True, text=True)
    return name.lower() in listed.stdout.lower()


def start():
    subprocess.Popen([str(BIN / FRONTEND)], creationflags=subprocess.DETACHED_PROCESS | subprocess.CREATE_NEW_PROCESS_GROUP,
                     close_fds=True)


def check():
    problems = []
    for name in (FRONTEND, CORE) + DLLS:
        if not (BIN / name).is_file():
            problems.append(f'missing {BIN / name}')
    for prefix in MODEL_FILES[:4]:
        if not any(p.name.startswith(prefix) for p in MODEL_DIR.glob('*')):
            problems.append(f'model has no {prefix}* in {MODEL_DIR}')
    if autostart() != f'"{BIN / FRONTEND}"':
        problems.append('not started with Windows')
    if not running(FRONTEND):
        problems.append(f'{FRONTEND} is not running')
    for line in problems:
        print('FAIL ', line)
    if not problems:
        print('PASS  installed, starts with Windows, running')
    return 1 if problems else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('command', choices=('install', 'check', 'uninstall'))
    parser.add_argument('--toolchain', help='rustup toolchain, e.g. stable-x86_64-pc-windows-gnullvm')
    parser.add_argument('--model-archive', type=pathlib.Path, help='reuse a downloaded model .tar.bz2')
    parser.add_argument('--no-start', action='store_true', help='install without starting it now')
    parser.add_argument('--remove-model', action='store_true', help='uninstall: also delete the model')
    args = parser.parse_args()
    if args.command == 'check':
        return check()
    if args.command == 'uninstall':
        stop_frontend()
        set_autostart(False)
        shutil.rmtree(BIN, ignore_errors=True)
        if args.remove_model:
            shutil.rmtree(MODEL_DIR, ignore_errors=True)
        print('uninstalled; settings stay in %APPDATA%\\rime-flow\\voice.ini')
        return 0
    outputs = build(args.toolchain)
    fetch_model(args.model_archive)
    stop_frontend()
    copy_programs(outputs)
    set_autostart(True)
    if not args.no_start:
        start()
        time.sleep(1)
    return check() if not args.no_start else 0


if __name__ == '__main__':
    sys.exit(main())
