"""Add the mixed-input plugin to a Wanxiang user directory, or take it out again.

Only new files are added, plus one marked block at the end of wanxiang.custom.yaml. Existing
files, dictionaries and learning records are not touched. Nothing is deployed: redeploy from
the Weasel menu afterwards.

Every file the installer writes is listed with its SHA-256 in mixed-input/installed.tsv.
Uninstall removes a file only when it is listed there and still has a listed content; any
other file of the same name, or one edited since, is kept and named in a warning.
"""
import argparse
import contextlib
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

if __package__:
    from .build_pack import NAME, build
else:
    from build_pack import NAME, build

PROJECT = Path(__file__).resolve().parents[1]
NATIVE = {'linux': 'librime_mixed_input.so', 'darwin': 'librime_mixed_input.dylib'}.get(
    sys.platform, 'rime_mixed_input.dll')
# Squirrel's librime-lua plugin, which provides Lua to a library built with --features squirrel.
SQUIRREL_LUA = b'@rpath/librime-lua.dylib'
QUARANTINE = 'com.apple.quarantine'
CUSTOM = 'wanxiang.custom.yaml'
BEGIN, END = '  # >>> rime-mixed-input\n', '  # <<< rime-mixed-input\n'
KEYS = 'key_binder/bindings/+'
LINES = {
    # First processor, so that the revision keys are seen before Wanxiang's own bindings.
    'engine/processors/@before 0': 'lua_processor@*mixed_hooks*P',
    'translator/packs/@before 0': 'mixed_birds',
    'engine/translators/@next': 'lua_translator@*mixed_split',
    'engine/filters/@before 0': 'lua_filter@*mixed_hooks*D',
    'engine/filters/@next': 'lua_filter@*mixed_hooks*F',
    # Recent explicit choices (lua/mixed_recent.lua); passes candidates through unless enabled.
    'engine/filters/+': '[lua_filter@*mixed_hooks*R, lua_filter@*mixed_hooks*E]',
    'switches/@next': '{name: mixed_input_off, states: [中英混输开, 中英混输关]}',
    # Several sentences for the sentence model (lua/mixed_rank.lua); librime before 1.17 ignores it.
    'translator/max_sentences': '8',
    'switches/@after last': '{name: sentence_rank_off, states: [整句优选开, 整句优选关]}',
    # Wanxiang flips its display switches with Ctrl+A, S, E, T and G while candidates are shown,
    # which is easily hit when meaning "select all" or "save". The later binding wins; the option
    # it names does not exist, the way Wanxiang itself disables Ctrl+K. The switches stay in the menu.
    KEYS: '[' + ', '.join(
        f'{{when: {when}, accept: Control+{key}, toggle: xxxxx}}'
        for when, keys in (('has_menu', 'asetg'), ('composing', 'g')) for key in keys) + ']',
}
PACK_LINE = {'translator/packs/@next': NAME}
MANIFEST = 'mixed-input/installed.tsv'
TABLE = f'build/{NAME}.table.bin'


def plan(terms):
    files = {
        'lua/mixed_hooks.lua': PROJECT / 'lua/mixed_hooks.lua',
        'lua/mixed_split.lua': PROJECT / 'lua/mixed_split.lua',
        'lua/mixed_recent.lua': PROJECT / 'lua/mixed_recent.lua',
        'lua/mixed_rank.lua': PROJECT / 'lua/mixed_rank.lua',
        'lua/mixed_emoji.lua': PROJECT / 'lua/mixed_emoji.lua',
        'lua/mixed_revise_menu.lua': PROJECT / 'lua/mixed_revise_menu.lua',
        'lua/mixed_voice.lua': PROJECT / 'lua/mixed_voice.lua',
        f'mixed-input/{NATIVE}': PROJECT / 'target/release' / NATIVE,
        'mixed-input/english.tsv': PROJECT / 'private/english.tsv',
        'mixed-input/pinyin.tsv': PROJECT / 'private/pinyin.tsv',
        'mixed-input/sentence.model': PROJECT / 'private/sentence.model',
        'mixed-input/segment.params': PROJECT / 'data/segment.params',
        'mixed_birds.dict.yaml': PROJECT / 'data/mixed_birds.dict.yaml',
    }
    if terms:
        files['mixed-input/terms.tsv'] = terms
    return files


def add_block(text, lines):
    """`text` with the block appended to its patch, or an error when that is not safe."""
    if not text.strip():
        text = 'patch:\n'
    top = re.findall(r'^[^\s#].*$', text, re.M)
    body = re.findall(r'^( +)[^\s#-]', text, re.M)
    def present(key):
        return re.search(rf'^\s*["\']?{re.escape(key)}["\']?\s*:', text, re.M)

    # Rime applies @after 0 before @before 0, which would leave Wanxiang's
    # super_processor ahead of revision and let it consume digits and apostrophes.
    first = 'engine/processors/@before 0'
    if first in lines and present(first):
        lines = dict(lines)
        lines['engine/processors/@before 1'] = lines.pop(first)
    # Someone who adds bindings of their own decides about these keys, too.
    if KEYS in lines and present(KEYS):
        lines = {k: v for k, v in lines.items() if k != KEYS}
    taken = [key for key in lines if present(key)]
    if top != ['patch:'] or (body and min(map(len, body)) != 2) or '\t' in text or taken:
        raise SystemExit(f'{CUSTOM} has a layout or keys this script cannot extend safely {taken or ""}; '
                         'add these lines under "patch:" yourself:\n'
                         + ''.join(f'  {k}: {v}\n' for k, v in lines.items()))
    if not text.endswith('\n'):
        text += '\n'
    return text + BEGIN + ''.join(f'  {k}: {v}\n' for k, v in lines.items()) + END


def drop_block(text):
    """`text` without the marked block, or None when there is no block."""
    if BEGIN not in text:
        return None
    if text.count(BEGIN) != 1 or text.count(END) != 1 or text.index(END) < text.index(BEGIN):
        raise SystemExit(f'the marked block in {CUSTOM} was edited; remove it by hand')
    head, rest = text.split(BEGIN)
    return head + rest.split(END)[1]


def read(path):
    return path.read_bytes().decode('utf-8') if path.exists() else ''


def write(path, text):
    """Replace `path` in one step, so an interrupted write never leaves part of it behind."""
    tmp = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
    try:
        with tmp:
            tmp.write(text.encode('utf-8'))
        # A temporary file is private; a file that was already there keeps its own permissions.
        if os.name == 'posix' and path.exists():
            shutil.copymode(path, tmp.name)
        os.replace(tmp.name, path)
    finally:
        Path(tmp.name).unlink(missing_ok=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_manifest(user):
    """{name: set of SHA-256} of files the installer wrote, empty when there is no list."""
    owned = {}
    lines = read(user / MANIFEST).splitlines()
    if (user / MANIFEST).exists() and (not lines or not lines[0].startswith('# files written by tools/install.py;')):
        raise SystemExit(f'Unrecognized {MANIFEST}, no files changed')
    for line in lines:
        if line and not line.startswith('#') and '\t' in line:
            name, hashes = line.split('\t', 1)
            owned.setdefault(name, set()).update(h for h in hashes.split(',') if h)
    return owned


def write_manifest(user, owned):
    if not owned:
        (user / MANIFEST).unlink(missing_ok=True)
        return
    (user / MANIFEST).parent.mkdir(parents=True, exist_ok=True)
    write(user / MANIFEST, '# files written by tools/install.py; uninstall removes only these\n'
          + ''.join(f'{n}\t{",".join(sorted(h))}\n' for n, h in sorted(owned.items())))


def check_terms(path):
    """(non-blank rows, problems) of a personal list, read the way the plugin reads it.

    A problem is (line number, reason) for a row outside the install format, or (0, reason) when it
    ignores the whole list. Reasons never quote the row, which may be private.
    """
    try:
        if path.stat().st_size > 1024 * 1024:
            return [], [(0, 'is over 1 MiB')]
        text = path.read_bytes().decode('utf-8')
    except UnicodeDecodeError:
        return [], [(0, 'is not UTF-8')]
    except OSError as e:
        return [], [(0, f'cannot be read ({e.strerror})')]
    # Rust str::lines accepts CRLF but leaves a bare final CR in the field.
    lines = text.removeprefix('\ufeff').replace('\r\n', '\n').split('\n')
    rows, problems = [], []
    for n, line in enumerate(lines, 1):
        if not line.strip():
            continue
        rows.append(line)
        fields = line.split('\t')
        if len(fields) != 3:
            problems.append((n, 'needs word, code and weight separated by tabs'))
        elif not re.fullmatch('[a-z]{3,24}', fields[1]):
            problems.append((n, 'code must be 3 to 24 lowercase letters'))
        elif not re.fullmatch('[0-9]{1,7}', fields[2]) or not 1 <= int(fields[2]) <= 1_000_000:
            problems.append((n, 'weight must be a whole number from 1 to 1000000'))
        elif not (
            fields[0].isascii()
            and fields[0].strip() == fields[0]
            and all(0x20 <= ord(c) <= 0x7E for c in fields[0])
            and any(c.isalnum() for c in fields[0])
        ) and not re.fullmatch('[一-鿿]{2,8}', fields[0]):
            problems.append((n, 'word must be printable ASCII with a code or 2 to 8 Chinese characters'))
    if len(rows) > 2000:
        return [], [(0, 'has over 2000 rows')]
    return rows, problems


def check(user):
    """Report what the plugin makes of the installed personal list. Reads only."""
    path = user / 'mixed-input/terms.tsv'
    if not path.is_file():
        print(f'No personal list at {path}; mixed input runs without one.')
        return 0
    _, problems = check_terms(path)
    for n, reason in problems:
        print(f'{path}: line {n}: {reason}; invalid install format' if n else
              f'{path} {reason}; the plugin ignores the whole list and keeps the base mixed input')
    if not problems:
        print(f'{path} is valid.')
        return 0
    print('Fix or restore the file, then restart Weasel or redeploy. Rows in Chinese only reach the '
          'dictionary pack through install --terms.', file=sys.stderr)
    return 1


@contextlib.contextmanager
def _transaction(user):
    """Publish by atomic replacement. Keep originals until the final manifest is in place."""
    stage = Path(tempfile.mkdtemp(prefix='.mixed-install-', dir=user))
    undo = contextlib.ExitStack()
    published = set()

    def publish(name):
        path = user / name
        if not path.parent.exists():
            path.parent.mkdir()
            undo.callback(path.parent.rmdir)
        if path.is_symlink():
            raise SystemExit(f'Refusing to replace symbolic link: {name}')
        # The manifest is published twice; restore the pre-install version, not the interim one.
        original = stage / 'originals' / name
        if name not in published and path.exists():
            original.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, original)
        # Preserve existing file permissions (for example wanxiang.custom.yaml) across replacement.
        if os.name == 'posix' and path.exists():
            shutil.copymode(path, stage / name)
        os.replace(stage / name, path)
        if name not in published:
            if original.exists():
                undo.callback(os.replace, original, path)
            else:
                undo.callback(path.unlink, missing_ok=True)
            published.add(name)

    try:
        yield stage, publish
    except BaseException as error:
        try:
            undo.close()
        except OSError as failure:
            raise SystemExit(f'Rollback incomplete; recovery files kept at {stage}: {failure}') from error
        shutil.rmtree(stage)
        if isinstance(error, PermissionError):
            raise SystemExit(f'{error}. Check permissions and stop the input method first.') from error
        raise
    else:
        shutil.rmtree(stage)


def install(user, terms=None):
    if not (user / 'wanxiang.schema.yaml').is_file():
        raise SystemExit(f'{user} is not a Wanxiang user directory')
    files = plan(terms)
    missing = [str(p) for p in files.values() if not p.is_file()]
    if missing:
        raise SystemExit('build the plugin and its word lists first; missing: ' + ', '.join(missing))
    pack = ''
    if terms:
        rows, problems = check_terms(terms)
        if problems:
            n, reason = problems[0]
            raise SystemExit(f'Invalid term at line {n} ({reason}), no files changed' if n
                             else f'Personal list {reason}, no files changed')
        pack, count, skipped = build(rows)
        print(f'{count} Chinese terms, {skipped} skipped because their reading is unknown')
        pack = pack if count else ''
    original = read(user / CUSTOM)
    previous = drop_block(original.replace('\r\n', '\n'))
    upgrade = previous is not None
    # An upgrade without --terms keeps the personal terms that are already installed.
    marked = original.replace('\r\n', '\n').partition(BEGIN)[2].partition(END)[0]
    keep_pack = (upgrade and not terms and f'translator/packs/@next: {NAME}\n' in marked
                 and (user / f'{NAME}.dict.yaml').is_file())
    # Windows line endings are kept: the block is written in the file's own style.
    crlf = '\r\n' in original
    text = add_block(previous if upgrade else original.replace('\r\n', '\n'),
                     {**LINES, **(PACK_LINE if pack or keep_pack else {})})
    existing = [] if upgrade else [n for n in [*files, f'{NAME}.dict.yaml'] if (user / n).exists()]
    if existing:
        raise SystemExit('these files already exist and were left alone: ' + ', '.join(existing))
    owned = read_manifest(user)
    dictionary = f'{NAME}.dict.yaml'
    final = {name: {digest(source)} for name, source in files.items()}
    if pack:
        final[dictionary] = {hashlib.sha256(pack.encode('utf-8')).hexdigest()}
    # A legacy marker alone cannot prove ownership. Never adopt a user's changes on upgrade.
    changed = []
    for name, hashes in final.items():
        path = user / name
        if path.is_file():
            current = digest(path)
            if current not in owned.get(name, ()):
                raise SystemExit(f'Unmanaged or edited {name}, no files changed')
            if current in hashes:
                continue
        changed.append(name)
    if pack and (user / TABLE).exists() and dictionary not in owned:
        raise SystemExit(f'Unmanaged {TABLE}, no files changed')

    with _transaction(user) as (stage, publish):
        backup = CUSTOM + '.before-mixed-input'
        if original and not upgrade and not (user / backup).exists():
            write(stage / backup, original)
            publish(backup)
        # Keep both versions uninstallable if the process is killed between replacements.
        for name, hashes in final.items():
            owned.setdefault(name, set()).update(hashes)
        write_manifest(stage, owned)
        publish(MANIFEST)
        for name in changed:
            if name == dictionary:
                write(stage / name, pack)
            else:
                (stage / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(files[name], stage / name)
                if sys.platform == 'darwin' and name == f'mixed-input/{NATIVE}':
                    unquarantine(stage / name)
            publish(name)
        write(stage / CUSTOM, text.replace('\n', '\r\n') if crlf else text)
        publish(CUSTOM)
        write_manifest(stage, {**owned, **final})
        publish(MANIFEST)
    print('Upgraded.' if upgrade else 'Installed.', 'Redeploy Rime to load it.')


def uninstall(user):
    owned = read_manifest(user)
    original = read(user / CUSTOM)
    text = drop_block(original.replace('\r\n', '\n'))
    if text is not None:
        if text.strip() == 'patch:':
            (user / CUSTOM).unlink()
        else:
            write(user / CUSTOM, text.replace('\n', '\r\n') if '\r\n' in original else text)
    if text is not None and not owned:
        # Installed by a version without the list: the block shows the installer ran, and a
        # file that is byte for byte what this checkout installs is taken as its own.
        for name, source in plan(False).items():
            if source.is_file():
                owned[name] = {digest(source)}
    dictionary = f'{NAME}.dict.yaml'
    kept, stuck = [], []
    for name in [*plan(True), dictionary]:
        path = user / name
        if not path.is_file():
            continue
        try:
            ours = digest(path) in owned.get(name, ())
        except OSError:
            stuck.append(name)
            continue
        if not ours:
            kept.append(name)
            continue
        try:
            path.unlink()
        except PermissionError:
            stuck.append(name)
    # The compiled table belongs to the dictionary: it goes once that dictionary was ours and
    # is gone, and stays otherwise.
    if (user / TABLE).exists():
        if dictionary in owned and not (user / dictionary).exists():
            try:
                (user / TABLE).unlink()
            except PermissionError:
                stuck.append(TABLE)
        else:
            kept.append(TABLE)
    # Only what is still to be removed stays listed, so the next run can finish the job.
    write_manifest(user, {n: h for n, h in owned.items()
                          if n in stuck or (n == dictionary and TABLE in stuck)})
    folder = user / 'mixed-input'
    if folder.is_dir() and not any(folder.iterdir()):
        folder.rmdir()
    elif (folder / 'learned.tsv').exists():
        print(f'Kept the remembered choices in {folder / "learned.tsv"}')
    if kept:
        print('Kept files that this installer did not write or that changed since: ' + ', '.join(kept)
              + '. Delete them yourself if they are not needed.', file=sys.stderr)
    if stuck:
        print('The plugin is switched off, but Rime still holds: ' + ', '.join(stuck)
              + '. Redeploy or restart Weasel, then run uninstall again.', file=sys.stderr)
        return 1
    print('Removed. Redeploy Rime to finish.')
    return 0


def unquarantine(path):
    """Clear the download flag a copy inherits, which would make dyld refuse the library.

    macOS refuses to load a quarantined library that is not notarized, and shutil.copyfile
    carries the flag over from a downloaded package. Running install is the user's consent.
    """
    try:
        flags = subprocess.run(['xattr', str(path)], capture_output=True, text=True, check=True).stdout
    except (OSError, subprocess.CalledProcessError):
        return
    if QUARANTINE in flags.split():
        subprocess.run(['xattr', '-d', QUARANTINE, str(path)], check=True)
        print(f'Cleared the download flag on {path.name}.')


def squirrel_library_error(path):
    """Why `path` cannot be Squirrel's plugin library, or None."""
    try:
        data = path.read_bytes()
    except OSError as err:
        return str(err)
    if b'_luaopen_rime_mixed_split' not in data:
        return f'{path} does not export luaopen_rime_mixed_split'
    if SQUIRREL_LUA not in data:
        return f'{path} is not linked to Squirrel\'s Lua'
    return None


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('action', choices=('install', 'uninstall', 'check'))
    p.add_argument('user', type=Path, help='Rime user directory, for example %%APPDATA%%\\Rime')
    p.add_argument('--terms', type=Path, help='reviewed terms.tsv made by prepare.py')
    args = p.parse_args()
    if args.action == 'install':
        if sys.platform == 'linux':
            import ctypes
            try:
                ctypes.CDLL(str(PROJECT / 'target/release' / NATIVE)).luaopen_rime_mixed_split
            except (OSError, AttributeError) as err:
                p.error(f'{err}; build with cargo build --locked --release --features lua55')
        elif sys.platform == 'darwin':
            # Its Lua symbols resolve only inside Squirrel, so it cannot be loaded here to check.
            error = squirrel_library_error(PROJECT / 'target/release' / NATIVE)
            if error:
                p.error(f'{error}; build with cargo build --locked --release --lib --features squirrel')
        install(args.user, args.terms)
    else:
        sys.exit((check if args.action == 'check' else uninstall)(args.user))


if __name__ == '__main__':
    main()
