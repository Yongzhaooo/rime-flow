"""List or forget recent choices kept by lua/mixed_recent.lua in a Rime user directory.

  recent_choices.py list USER_DIR            inputs, their last choices and the one that leads
  recent_choices.py compact USER_DIR [--k K]    keep the active windows after stopping Rime
  recent_choices.py forget USER_DIR CODE [TEXT]   drop the choices of one input, or of one text

Forgetting appends a record, so the file keeps every earlier line. It is refused while an engine
uses the directory, because that engine keeps the choices in memory; start it again afterwards.
"""
import argparse
import os
import re
import sys
import tempfile
import time
from pathlib import Path

try:
    import fcntl
except ImportError:  # Windows
    fcntl = None

FILE = 'mixed-input/recent.tsv'
HEADER = '# mixed_recent v1'
RECORD = re.compile(r"^(\d+-\d+-\d+)\t(\d+)\t([a-z][a-z']{0,23})\t([^\t]+)\t([+-])\t\.$")
K = 3


def windows(data, k):
    lines = data.decode('utf-8', 'replace').splitlines()
    if not lines or lines[0] != HEADER or any(x.startswith('# mixed_recent v') and x != HEADER for x in lines):
        raise SystemExit('unrecognized recent choices version; left alone')
    seen, recent = set(), {}
    for line in lines:
        m = RECORD.fullmatch(line)
        if not m or m[1] in seen:
            continue
        if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9 .-]{0,23}|[^\x00-\x7f]{1,4}', m[4]) or '\ufffd' in m[4]:
            continue
        seen.add(m[1])
        code = m[3]
        if m[5] == '-':
            if code in recent:
                recent[code] = [r for r in recent[code] if r[4] != m[4]]
        else:
            recent[code] = (recent.get(code, []) + [m])[-(2 * k - 1):]
            if len(recent) > 256:
                del recent[next(iter(recent))]
    return recent


def read(path, k=K):
    if not path.exists():
        return {}
    return {code: [r[4] for r in rows] for code, rows in windows(path.read_bytes(), k).items()}


def compact(path, k):
    """Preserve original IDs and timestamps. Never unlink the live file first."""
    original = path.read_bytes()
    groups = windows(original, k)
    records = [r[0] for rows in groups.values() for r in rows]
    data = ('\n'.join([HEADER, *records]) + '\n').encode()
    if data == original:
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        name = Path(tmp.name)
    try:
        with name.open('wb') as out:
            out.write(data)
            out.flush()
            os.fsync(out.fileno())
        if name.read_bytes() != data or path.read_bytes() != original:
            raise SystemExit('journal changed during compaction; left alone')
        os.replace(name, path)
    finally:
        name.unlink(missing_ok=True)


def leader(texts, k=K):
    return next((t for t in dict.fromkeys(texts) if texts.count(t) >= k), None)


def running(user):
    """Databases an engine holds open.

    LevelDB opens its LOCK file exclusively on Windows; elsewhere it only takes an fcntl lock on it.
    """
    held = []
    for lock in user.rglob('*.userdb/LOCK'):
        try:
            with lock.open('r+b') as f:
                if fcntl:
                    fcntl.lockf(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            held.append(lock.parent.name)
    return held


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest='command', required=True)
    for name in ('list', 'forget', 'compact'):
        s = sub.add_parser(name)
        s.add_argument('user', type=Path)
        s.add_argument('--k', type=int, choices=range(1, 10), default=K)
        if name == 'forget':
            s.add_argument('code')
            s.add_argument('text', nargs='?')
    a = p.parse_args(argv)
    path = a.user / FILE
    recent = read(path, a.k)
    if a.command == 'list':
        for code, texts in sorted(recent.items()):
            if texts:
                print(f"{code}\t{' '.join(texts)}\t{leader(texts, a.k) or '-'}")
        return 0
    if held := running(a.user):
        raise SystemExit(f'an engine still uses {a.user} ({", ".join(held)}); stop it first')
    if a.command == 'compact':
        if path.exists():
            compact(path, a.k)
        return 0
    texts = [a.text] if a.text else sorted(set(recent.get(a.code, [])))
    if not texts or not any(t in recent.get(a.code, []) for t in texts):
        raise SystemExit(f'nothing kept for {a.code!r}')
    now = time.time_ns()
    with path.open('a', encoding='utf-8', newline='\n') as f:
        for n, text in enumerate(texts):
            f.write('\n' + '\t'.join([f'{now}-{os.getpid()}-{n}', str(now), a.code, text, '-', '.']) + '\n')
    print(f"forgot {', '.join(texts)} for {a.code}; start the engine again")
    return 0


if __name__ == '__main__':
    sys.exit(main())
