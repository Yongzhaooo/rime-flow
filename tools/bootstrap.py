"""Download the pinned public dictionaries and build private word tables.

The generated tables go to the git-ignored `private/` directory. Nothing is installed
into a Rime user directory. Run this once before `cargo build` and `tools/install.py`.

Sources:
- rime-wanxiang v18.4.0 (amzxyz/rime-wanxiang), CC BY 4.0.
- cspell-dicts software-terms at commit 04b42068... (streetsidesoftware/cspell-dicts), MIT.
- Sentence model of chinese-ime-lm (metasequoiaime/chinese-ime-lm), Apache 2.0; the file carries
  the attribution of its training text.
- Wanxiang LTS grammar, optional with --with-grammar.
"""
import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WANXIANG_VERSION = '18.4.0'
WANXIANG_URL = (
    'https://github.com/amzxyz/rime-wanxiang/releases/download/v18.4.0/rime-wanxiang-base.zip'
)
WANXIANG_SHA = '2531f0749f6b86b126c53bdca089fcd2e4052dce5d34e2cdeb9488fefb31d5d6'
GRAMMAR_URL = (
    'https://github.com/amzxyz/rime-wanxiang-data/releases/download/LTS/wanxiang-lts-zh-hans.gram'
)
GRAMMAR_SHA = '8faf066988a00fdd31e0d80f231e0b8db8ea78f3412b3214c700fd3ebb53af0e'
MODEL_URL = (
    'https://github.com/metasequoiaime/chinese-ime-lm/releases/download/rerank-v2-safetensors/rerank-6x256.safetensors'
)
MODEL_SHA = '6582643f0aa6f28d07717d752b20adf09f92ae240c6813bc48e35c016df64dfe'
CSPELL_COMMIT = '04b42068da706e029e7bb20539ccceace7d5216a'
CSPELL_DIR = f'https://raw.githubusercontent.com/streetsidesoftware/cspell-dicts/{CSPELL_COMMIT}/dictionaries/software-terms/src'
CSPELL_FILES = {
    'software-terms.txt': '0d3422b3b4a6ed3fc83cf38af67c665b97bb06f0db5db018f5478453cad12800',
    'coding-terms.txt': '559764adc73104e13b69f85cc59a3039ee5b9e5b712d31fd2840e86ba0990e8f',
    'computing-acronyms.txt': 'd561a54ff81ebac98e2563f371ed6629768a57344e46907c18c8c06ce87d3d1e',
    'software-tools.txt': 'ca8c70256dc3774b954bd9e81209bb71e559d7fe814a1922fbd8d80178100231',
}
ENGLISH_SHA = '922ac5ee8cd1bf2d978874ad4f60148ede8cdc716a3d6e08a05d850fdeedb954'
PINYIN_SHA = 'a840a6ba0cf1d927ee60865fea62113d83c9ba229481a7286db5300394c274bf'


def digest(path):
    h = hashlib.sha256()
    with path.open('rb') as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b''):
            h.update(chunk)
    return h.hexdigest()


def fetch(url, dest, expected):
    """Download url to dest unless it already has the expected SHA-256."""
    if dest.exists() and digest(dest) == expected:
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_name(dest.name + '.part')
    tmp.unlink(missing_ok=True)
    try:
        with urllib.request.urlopen(url, timeout=180) as response, tmp.open('wb') as out:
            shutil.copyfileobj(response, out, length=1024 * 1024)
        actual = digest(tmp)
        if actual != expected:
            raise SystemExit(f'SHA-256 mismatch for {dest.name}: got {actual}, expected {expected}')
        os.replace(tmp, dest)
    finally:
        tmp.unlink(missing_ok=True)
    return dest


def check_dir(directory, names, hashes):
    for name in names:
        path = directory / name
        if not path.is_file():
            raise SystemExit(f'missing {path}')
        if hashes and hashes[name] and digest(path) != hashes[name]:
            raise SystemExit(f'SHA-256 mismatch for {path}')


def build(data_dir, out_name, expected, command, force=False):
    target = data_dir / out_name
    # Package builds pass --force to verify the current source lists, even on a warm cache.
    if not force and target.exists():
        if digest(target) != expected:
            raise SystemExit(f'{target} exists with a different hash; pass --force to replace it')
        print(f'kept {target} ({expected[:12]}…)')
        return
    data_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=data_dir, prefix=f'.{out_name}.', suffix='.tmp',
                                     delete=False) as tmp_file:
        tmp = Path(tmp_file.name)
    tmp.unlink()
    try:
        subprocess.run(command + ['--out', str(tmp)], check=True)
        actual = digest(tmp)
        if actual != expected:
            raise SystemExit(f'generated {out_name} has unexpected SHA-256: {actual}')
        os.replace(tmp, target)
        print(f'built {target} ({actual[:12]}…)')
    finally:
        tmp.unlink(missing_ok=True)


def extract_wanxiang(zip_path, target):
    if (target / 'wanxiang.schema.yaml').is_file():
        return target
    target.parent.mkdir(parents=True, exist_ok=True)
    # Unpack next to the target, so that an interrupted run never looks like a finished one.
    with tempfile.TemporaryDirectory(dir=target.parent, prefix=f'.{target.name}.') as tmp:
        fresh = Path(tmp) / target.name
        with zipfile.ZipFile(zip_path) as zf:
            zf.extractall(fresh)
        if not (fresh / 'wanxiang.schema.yaml').is_file():
            raise SystemExit(f'{zip_path} does not contain wanxiang.schema.yaml')
        if target.exists():
            shutil.rmtree(target)
        os.replace(fresh, target)
    return target


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--data-dir', type=Path, default=ROOT / 'private',
                        help='output for english.tsv, pinyin.tsv and sentence.model (default: private)')
    parser.add_argument('--work-dir', type=Path, default=ROOT / '.work',
                        help='cache for downloaded sources (default: .work)')
    parser.add_argument('--wanxiang-dir', type=Path,
                        help='already extracted rime-wanxiang-base v18.4.0 directory')
    parser.add_argument('--wanxiang-zip', type=Path,
                        help='local rime-wanxiang-base.zip; verified against the pinned hash')
    parser.add_argument('--cspell-dir', type=Path,
                        help='local directory with the four cspell software-terms lists')
    parser.add_argument('--with-grammar', action='store_true',
                        help='also download wanxiang-lts-zh-hans.gram (about 367 MiB)')
    parser.add_argument('--force', action='store_true',
                        help='replace existing generated tables in --data-dir')
    args = parser.parse_args()

    if args.wanxiang_dir:
        wanxiang = args.wanxiang_dir.resolve()
    else:
        zpath = args.wanxiang_zip.resolve() if args.wanxiang_zip else fetch(
            WANXIANG_URL, args.work_dir / f'rime-wanxiang-base-{WANXIANG_VERSION}.zip', WANXIANG_SHA)
        if digest(zpath) != WANXIANG_SHA:
            raise SystemExit(f'SHA-256 mismatch for {zpath}')
        wanxiang = extract_wanxiang(zpath, args.work_dir / 'wanxiang-src')
    if not (wanxiang / 'dicts/en.dict.yaml').is_file():
        raise SystemExit(f'{wanxiang} is not an extracted rime-wanxiang-base directory')

    if args.cspell_dir:
        cspell = args.cspell_dir.resolve()
        check_dir(cspell, CSPELL_FILES, CSPELL_FILES)
    else:
        cspell = args.work_dir / 'cspell-software-terms'
        cspell.mkdir(parents=True, exist_ok=True)
        for name, sha in CSPELL_FILES.items():
            fetch(f'{CSPELL_DIR}/{name}', cspell / name, sha)

    build(args.data_dir, 'english.tsv', ENGLISH_SHA,
          [sys.executable, '-B', str(ROOT / 'tools/build_english.py'),
           str(wanxiang / 'dicts/en.dict.yaml'), '--terms',
           *(str(cspell / name) for name in CSPELL_FILES),
           '--spelling', str(ROOT / 'data/tech_names.txt')], args.force)
    build(args.data_dir, 'pinyin.tsv', PINYIN_SHA,
          [sys.executable, '-B', str(ROOT / 'tools/build_pinyin.py'),
           str(wanxiang / 'dicts/zi.dict.yaml'), str(wanxiang / 'dicts/jichu.dict.yaml'),
           '--min-count', '1000'], args.force)

    fetch(MODEL_URL, args.data_dir / 'sentence.model', MODEL_SHA)

    if args.with_grammar:
        fetch(GRAMMAR_URL, args.work_dir / 'wanxiang-lts-zh-hans.gram', GRAMMAR_SHA)

    print('\nready. Next:')
    print('  cargo build --locked --release')
    print('  python3 -B tools/install.py install <copy-of-wanxiang-user-dir> --terms examples/terms.tsv')


if __name__ == '__main__':
    main()
