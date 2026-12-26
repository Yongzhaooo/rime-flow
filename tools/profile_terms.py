"""Preview, import, undo and restore personal terms in an isolated trial profile.

A trial profile is a private Rime directory that `init` marked. After init, commands are read-only
unless `--write` is given with the version the preview printed. A profile whose engine is
still running is refused, because the engine keeps choices in memory and would write them
back. Changes to spelling, choices or Chinese terms show after the engine restarts; Chinese
terms also need a redeploy. Only words, readings and small counts are stored, no sentences.
"""
import argparse
import csv
import hashlib
import json
import os
import re
import sys
from pathlib import Path

if __package__:
    from . import build_pack, prepare
    from .install import write
    from .recent_choices import running
else:
    import build_pack
    import prepare
    from install import write
    from recent_choices import running

KINDS = ('ih', 'dict', 'userdb', 'terms', 'notes')
MARK = 'mixed-input/trial-profile.json'
JOURNAL = 'mixed-input/trial-journal.json'
TERMS = 'mixed-input/terms.tsv'
CHOICES = 'mixed-input/learned.tsv'
PACK = f'{build_pack.NAME}.dict.yaml'
CODE_NAME = re.compile(r'(?<!`)`([^`\s]{1,24})`(?!`)')


class Refused(Exception):
    pass


reading = prepare.normalize


def why_not(word, code):
    if re.fullmatch('[A-Za-z]+', word):
        if len(word) < 4:
            return 'too short: the list holds names of 3 letters with a capital, or 4 and more'
        return 'longer than 24 letters' if len(word) > 24 else 'its keys differ from its letters'
    if re.search(r'[0-9]', word):
        return 'digits cannot be typed as part of a mixed sentence'
    if re.search(r'[^A-Za-z\u4e00-\u9fff]', word):
        return 'punctuation or spaces cannot be part of a term'
    if re.search('[A-Za-z]', word):
        return 'mixes Chinese and letters'
    return 'Chinese terms need 2 to 4 characters' if not prepare.HAN.fullmatch(word) else 'unusable reading'


def read_source(kind, path):
    """Yield (word, reading, count, problem) for every record that names a term."""
    if kind == 'ih':
        with path.open(encoding='utf-8-sig', newline='') as f:
            for word in dict.fromkeys(row.get('word') or '' for row in csv.DictReader(f)):
                if not prepare.HAN.fullmatch(word):
                    yield word, '', 0, 'this source only supplies Chinese words of 2 to 4 characters'
    if kind == 'notes':
        text = path.read_text(encoding='utf-8-sig')
        names = {n: text.count(f'`{n}`') for n in CODE_NAME.findall(text)}
        for name, n in names.items():
            if not prepare.EN.fullmatch(name):
                if n >= 2 and reading(name):
                    yield name, '', n, ''
                else:
                    yield name, '', n, why_not(name, '') if not reading(name) else 'seen only once'
            elif n < 2:
                yield name, '', n, 'seen only once'
    with path.open(encoding='utf-8-sig') as f:
        for word, code, count in prepare.records(kind, f):
            yield word, code, count, ''


def review(sources):
    """Return (terms, log). `terms` maps (word, code) to a weight; each log row explains one record."""
    log, found, deleted = [], {}, {}
    for kind, path in sources:
        for word, code, count, problem in read_source(kind, path):
            row = {'word': word, 'source': f'{kind}:{path.name}', 'count': count, 'result': 'kept', 'reason': ''}
            log.append(row)
            term = None if problem else reading(word, code)
            if kind == 'userdb' and count <= 0:
                deleted[word.lower()] = row['source']
                row.update(result='deleted', reason='marked as deleted in this snapshot')
            elif not term or count <= 0:
                row.update(result='skipped', reason=problem or why_not(word, code))
            else:
                row['term'] = term
                found.setdefault(term, []).append(row)
    weight = {t: max(min(r['count'], 1_000_000) for r in rows) for t, rows in found.items()}
    for term, rows in found.items():
        for row in rows[1:]:
            row.update(result='duplicate', reason=f'same term as in {rows[0]["source"]}')
        if term[0].lower() in deleted:
            weight.pop(term)
            for row in rows:
                row.update(result='skipped', reason=f'deleted in {deleted[term[0].lower()]}')
    # One key can only have one spelling: the engine would silently use the last row.
    for code in {c for w, c in weight if w.isascii()}:
        same = sorted((t for t in weight if t[1] == code and t[0].isascii()), key=lambda t: (-weight[t], t[0]))
        for term in same[1:]:
            weight.pop(term)
            for row in found[term]:
                row.update(result='skipped', reason=f'conflicts with the more frequent spelling {same[0][0]}')
    for word, code in weight:
        others = [w for w, c in weight if c == code and w != word]
        if others and found[word, code][0]['result'] == 'kept':
            found[word, code][0]['reason'] = f'shares its keys with {", ".join(others)}; the weight decides'
    return weight, log


def parse(text):
    """Require a valid list before rewriting a personal profile."""
    out = []
    for n, line in enumerate(text.splitlines(), 1):
        parts = line.split('\t')
        if (len(parts) != 3 or not re.fullmatch('[a-z]{3,24}', parts[1]) or not parts[0]
                or not re.fullmatch('[0-9]{1,7}', parts[2]) or not 1 <= int(parts[2]) <= 1_000_000):
            raise Refused(f'terms.tsv line {n} is invalid')
        out.append(parts)
    if len(out) > 2000:
        raise Refused(f'{len(out)} terms, the limit is 2000')
    return out


class Profile:
    def __init__(self, root):
        self.root = Path(root).resolve()
        try:
            self.owner = json.loads((self.root / MARK).read_text(encoding='utf-8'))['id']
        except (OSError, ValueError, KeyError):
            raise Refused(f'{self.root} is not a trial profile; run init on a private copy first') from None

    def text(self, name):
        path = self.root / name
        return path.read_bytes().decode('utf-8') if path.exists() else ''

    def lines(self, name):
        return self.text(name).splitlines(keepends=True)

    def version(self):
        """Identifies the term list, the choices and the journal as they are now."""
        h = hashlib.sha256(self.owner.encode())
        for name in (TERMS, CHOICES, PACK, JOURNAL):
            h.update(self.text(name).encode() + b'\0')
        return h.hexdigest()[:12]

    def journal(self):
        return json.loads(self.text(JOURNAL) or '[]')

    def running(self):
        """Databases that an engine holds open."""
        return running(self.root)

    def save(self, changes, entry, expected):
        """Write `changes` ({file: lines}) and one journal entry, after checking owner, version and engine.

        Returns whether the Chinese dictionary changed and needs a redeploy."""
        if not changes.keys() <= {TERMS, CHOICES}:
            raise Refused('unexpected path in profile change')
        if Profile(self.root).owner != self.owner:
            raise Refused('the profile changed hands')
        if held := self.running():
            raise Refused(f'an engine still uses this profile ({", ".join(sorted(held))}); stop it first')
        if expected != self.version():
            raise Refused(f'the profile is at version {self.version()}, not {expected}; look again before writing')
        parse(''.join(changes.get(TERMS, self.lines(TERMS))))
        files = {name: ''.join(lines) for name, lines in changes.items()}
        if TERMS in files:
            pack, kept, _ = build_pack.build(files[TERMS].splitlines())
            if kept or (self.root / PACK).exists():
                files[PACK] = pack
        files[JOURNAL] = json.dumps(self.journal() + [entry], ensure_ascii=False, indent=1) + '\n'
        redeploy = PACK in files and files[PACK] != self.text(PACK)
        for name, text in files.items():
            path = self.root / name
            path.parent.mkdir(exist_ok=True)
            write(path, text)
        return redeploy


def init(root):
    root = Path(root).resolve()
    if (root / 'installation.yaml').exists() or any(root.rglob('*.userdb')):
        raise Refused('this Rime directory has been used; only a fresh private copy can become a trial profile')
    if (root / MARK).exists():
        raise Refused('already a trial profile')
    if not (root / 'build/wanxiang.schema.yaml').is_file():
        raise Refused(f'{root} is not a Rime directory')
    (root / MARK).parent.mkdir(exist_ok=True)
    (root / MARK).write_text(json.dumps({'id': os.urandom(8).hex()}) + '\n', encoding='utf-8', newline='\n')


def row_word(line):
    return line.split('\t', 1)[0].lower()


def show(profile, word):
    """What the profile says about one word; everything the candidates depend on besides the host."""
    terms = [line.rstrip('\r\n') for line in profile.lines(TERMS) if row_word(line) == word.lower()]
    choice = next((int(line.split('\t')[1]) for line in profile.lines(CHOICES) if row_word(line) == word.lower()), 0)
    return {'word': word, 'term rows': terms, 'choices': choice,
            'effect': 'raised' if choice > 0 else 'lowered' if choice < 0 else 'none',
            'undone': [e['id'] for e in profile.journal()
                       if e['op'] == 'undo' and e['word'] == word.lower() and not restored(profile, e['id'])]}


def restored(profile, entry_id):
    return any(e['op'] == 'restore' and e['of'] == entry_id for e in profile.journal())


def plan_add(profile, sources):
    weight, log = review(sources)
    old = {row_word(line) if line[0].isascii() else line.split('\t', 1)[0] for line in profile.lines(TERMS)}
    new = []
    for (word, code), n in sorted(weight.items()):
        if (word.lower() if word.isascii() else word) in old:
            next(r for r in log if r.get('term') == (word, code)).update(result='present', reason='already in this profile')
        else:
            new.append(f'{word}\t{code}\t{n}\n')
    entry = {'id': len(profile.journal()) + 1, 'op': 'add', 'rows': new}
    return {TERMS: profile.lines(TERMS) + new} if new else {}, entry, log


def plan_undo(profile, word, part):
    removed, changes = {}, {}
    for name in (TERMS, CHOICES):
        if part in ('both', 'term' if name == TERMS else 'choices'):
            lines = profile.lines(name)
            hits = [[i, line] for i, line in enumerate(lines) if row_word(line) == word.lower()]
            if hits:
                removed[name] = hits
                changes[name] = [line for line in lines if row_word(line) != word.lower()]
    if not removed:
        raise Refused(f'nothing to undo for {word!r}')
    return changes, {'id': len(profile.journal()) + 1, 'op': 'undo', 'word': word.lower(), 'removed': removed}


def plan_restore(profile, entry_id):
    entry = next((e for e in profile.journal() if e['id'] == entry_id and e['op'] == 'undo'), None)
    if not entry or restored(profile, entry_id):
        raise Refused(f'{entry_id} is not an undo that can be restored')
    changes = {}
    for name, hits in entry['removed'].items():
        if name not in (TERMS, CHOICES):
            raise Refused('unexpected path in undo entry')
        lines = profile.lines(name)
        if any(row_word(line) == entry['word'] for line in lines):
            raise Refused(f'{entry["word"]!r} has a newer entry in {name}; undo that one first')
        for i, line in hits:
            lines.insert(min(i, len(lines)), line)
        changes[name] = lines
    return changes, {'id': len(profile.journal()) + 1, 'op': 'restore', 'word': entry['word'], 'of': entry_id}


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest='command', required=True)
    for name in ('init', 'preview', 'show', 'add', 'undo', 'restore'):
        s = sub.add_parser(name)
        if name != 'preview':
            s.add_argument('profile', type=Path)
        if name in ('preview', 'add'):
            for kind in KINDS:
                s.add_argument('--' + kind, action='append', type=Path, default=[])
        if name in ('show', 'undo'):
            s.add_argument('word')
        if name == 'undo':
            s.add_argument('--part', choices=('both', 'term', 'choices'), default='both')
        if name == 'restore':
            s.add_argument('id', type=int)
        if name in ('add', 'undo', 'restore'):
            s.add_argument('--write', metavar='VERSION', help='apply, if the profile is still at this version')
    args = p.parse_args(argv)
    try:
        if args.command == 'init':
            return init(args.profile)
        if args.command in ('preview', 'add'):
            sources = [(k, path) for k in KINDS for path in getattr(args, k)]
        if args.command == 'preview':
            log = review(sources)[1]
        else:
            profile = Profile(args.profile)
            if args.command == 'show':
                return print(json.dumps(show(profile, args.word), ensure_ascii=False, indent=1))
            if args.command == 'add':
                changes, entry, log = plan_add(profile, sources)
            elif args.command == 'undo':
                changes, entry = plan_undo(profile, args.word, args.part)
            else:
                changes, entry = plan_restore(profile, args.id)
        if args.command in ('preview', 'add'):
            for r in log:
                print(f"{r['result']:<9} {r['word']:<14} {r['count']:>4}  {r['source']:<22} {r['reason']}")
        if args.command == 'preview':
            return
        print(json.dumps(entry, ensure_ascii=False))
        if not changes:
            return print('nothing to change')
        if not args.write:
            return print(f'preview only; repeat with --write {profile.version()}')
        redeploy = profile.save(changes, entry, args.write)
        print(f'written as {entry["id"]}; start the engine again' + (' and redeploy' if redeploy else ''))
    except (Refused, ValueError) as e:
        sys.exit(f'refused: {e}')


if __name__ == '__main__':
    main()
