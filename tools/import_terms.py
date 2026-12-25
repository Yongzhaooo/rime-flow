"""Import reviewed terms into a trial profile by source, and take a source back out again.

Builds on profile_terms.py: the same trial profile, readers, review and journal. What it adds is
provenance. Every import records which terms its source supports. Revoking a source removes only
the rows that import added and that no other active source still supports; rows the user wrote
by hand are never removed. A word the user rejected stays out of later imports until unrejected.

Every command previews first and prints a token; it writes only when given that token, and the
token changes when the profile, the journal or a source file changed after the preview.

  import_terms.py preview PROFILE --notes a.md --ih h.csv ...    (also --docs, see below)
  import_terms.py add PROFILE --notes a.md ... --write TOKEN
  import_terms.py sources PROFILE
  import_terms.py revoke PROFILE SOURCE [--write TOKEN]          SOURCE is the id `sources` shows
  import_terms.py reactivate PROFILE SOURCE [--write TOKEN]
  import_terms.py reject PROFILE WORD [--write TOKEN]
  import_terms.py unreject PROFILE WORD [--write TOKEN]

--docs takes Markdown files as one source that counts documents, not mentions: a `name` in
backticks needs two documents, and copies of one document or of one paragraph count once.
"""
import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

if __package__:
    from . import profile_terms as pt
else:
    import profile_terms as pt

KINDS = (*pt.KINDS, 'docs')
# Written before a change and removed after it, so that a write cut short can be finished.
PENDING = 'mixed-input/import-pending.json'


def key(word):
    return word.lower() if word.isascii() else word


def source_id(kind, files):
    h = hashlib.sha256(kind.encode())
    for path in files:
        h.update(b'\0' + path.read_bytes())
    return h.hexdigest()[:12]


def doc_terms(files):
    """(word, code, documents) of names in backticks seen in two independent documents."""
    docs, seen = {}, set()
    for path in files:
        text = path.read_bytes().decode('utf-8-sig').replace('\r\n', '\n')
        paras = {p.strip() for p in re.split(r'\n\s*\n', text) if p.strip()} - seen
        seen |= paras
        body = '\n\n'.join(sorted(paras))
        for name in set(pt.CODE_NAME.findall(body)):
            docs.setdefault(name, set()).add(path)
    return docs


def supported(kind, files):
    """({(word, code): weight}, log rows) a source supports, read the way profile_terms reads it."""
    if kind == 'docs':
        weight, log = {}, []
        for name, where in sorted(doc_terms(files).items()):
            term = pt.reading(name)
            ok = term and len(where) >= 2
            log.append({'word': name, 'source': f'docs:{len(files)} files', 'count': len(where),
                        'result': 'kept' if ok else 'skipped',
                        'reason': '' if ok else 'seen in one document only' if term else pt.why_not(name, '')})
            if ok:
                weight[term] = max(weight.get(term, 0), len(where))
        return weight, log
    return pt.review([(kind, path) for path in files])


def state(profile):
    """Sources by id, rejected words and the journal ids of imports, from the profile journal."""
    sources, rejected = {}, set()
    for e in profile.journal():
        if e['op'] == 'import':
            sources[e['source']] = {**e, 'active': True}
        elif e['op'] in ('revoke', 'reactivate') and e['source'] in sources:
            sources[e['source']]['active'] = e['op'] == 'reactivate'
            if e['op'] == 'reactivate':
                sources[e['source']]['added'] = sources[e['source']].get('added', []) + e['added']
        elif e['op'] == 'reject':
            rejected.add(e['word'])
        elif e['op'] == 'unreject':
            rejected.discard(e['word'])
            for s in sources.values():
                if any(key(w) == e['word'] for w, _, _ in s['supports']):
                    s['added'] = s.get('added', []) + e['added']
    return sources, rejected


def rows_of(lines):
    return [line.rstrip('\r\n').split('\t') for line in lines]


def adding(profile, supports, rejected):
    """Rows to append for `supports`, skipping words already present or rejected."""
    present = {key(r[0]) for r in rows_of(profile.lines(pt.TERMS)) if r and r[0]}
    return [f'{w}\t{c}\t{n}\n' for (w, c), n in sorted(supports.items()) if key(w) not in present | rejected]


def token(profile, plan):
    return hashlib.sha256((profile.version() + json.dumps(plan, ensure_ascii=False, sort_keys=True)).encode()).hexdigest()[:12]


def plan_import(profile, kind, files):
    sid = source_id(kind, files)
    sources, rejected = state(profile)
    supports, log = supported(kind, files)
    if not supports:
        raise pt.Refused('the source supports no term')
    if sid in sources:
        raise pt.Refused(f'source {sid} was imported already ({"active" if sources[sid]["active"] else "revoked; reactivate it"})')
    # Rows already there and supported by no source were written by the user; never take them.
    owned = {key(w) for s in sources.values() for w, _, _ in s['supports']}
    manual = sorted({key(r[0]) for r in rows_of(profile.lines(pt.TERMS)) if r and r[0]} - owned)
    added = adding(profile, supports, rejected)
    entry = {'id': len(profile.journal()) + 1, 'op': 'import', 'source': sid, 'kind': kind,
             'names': [p.name for p in files], 'sha256': [hashlib.sha256(p.read_bytes()).hexdigest() for p in files],
             'supports': [[w, c, n] for (w, c), n in sorted(supports.items())], 'added': added, 'manual': manual}
    return ({pt.TERMS: profile.lines(pt.TERMS) + added} if added else {}), entry, log


def plan_revoke(profile, sid):
    sources, _ = state(profile)
    src = sources.get(sid)
    if not src or not src['active']:
        raise pt.Refused(f'{sid} is not an active source')
    others = {key(w) for s in sources.values() if s['active'] and s['source'] != sid for w, _, _ in s['supports']}
    # A word another import added counts too: that import may be revoked already.
    imported = {key(row.split('\t', 1)[0]) for s in sources.values() for row in s.get('added', [])}
    mine = {key(w) for w, _, _ in src['supports']} & imported
    lines = profile.lines(pt.TERMS)
    removed = [[i, line] for i, line in enumerate(lines) if key(line.split('\t', 1)[0]) in mine - others]
    gone = {i for i, _ in removed}
    entry = {'id': len(profile.journal()) + 1, 'op': 'revoke', 'source': sid, 'removed': removed,
             'kept': sorted(mine & others)}
    return ({pt.TERMS: [line for i, line in enumerate(lines) if i not in gone]} if removed else {}), entry


def plan_reactivate(profile, sid):
    sources, rejected = state(profile)
    src = sources.get(sid)
    if not src or src['active']:
        raise pt.Refused(f'{sid} is not a revoked source')
    added = adding(profile, {(w, c): n for w, c, n in src['supports']}, rejected)
    entry = {'id': len(profile.journal()) + 1, 'op': 'reactivate', 'source': sid, 'added': added}
    return ({pt.TERMS: profile.lines(pt.TERMS) + added} if added else {}), entry


def plan_reject(profile, word, op):
    sources, rejected = state(profile)
    word = key(word)
    if (op == 'reject') == (word in rejected):
        raise pt.Refused(f'{word!r} is {"already" if op == "reject" else "not"} rejected')
    lines = profile.lines(pt.TERMS)
    if op == 'unreject':
        # Active sources that support the word bring it back.
        back = {(w, c): n for s in sources.values() if s['active'] for w, c, n in s['supports'] if key(w) == word}
        added = adding(profile, back, rejected - {word})
        entry = {'id': len(profile.journal()) + 1, 'op': op, 'word': word, 'added': added}
        return ({pt.TERMS: lines + added} if added else {}), entry
    removed = [[i, line] for i, line in enumerate(lines) if key(line.split('\t', 1)[0]) == word]
    gone = {i for i, _ in removed}
    entry = {'id': len(profile.journal()) + 1, 'op': op, 'word': word, 'removed': removed}
    return ({pt.TERMS: [line for i, line in enumerate(lines) if i not in gone]} if removed else {}), entry


def digest(text):
    return hashlib.sha256(text.encode()).hexdigest()


def recover(profile):
    """Finish or drop a change that stopped between the term list and the journal."""
    path = profile.root / PENDING
    if not path.exists():
        return None
    p = json.loads(path.read_text(encoding='utf-8'))
    journal, now = profile.journal(), digest(profile.text(pt.TERMS))
    if p['entry'] in journal:
        result = 'already recorded'
    elif len(journal) != p['entry']['id'] - 1:
        raise pt.Refused(f'{PENDING} does not follow the journal; compare them by hand')
    elif now == p['before']:
        result = 'not written; dropped'
    elif now == p['after']:
        if held := profile.running():
            raise pt.Refused(f'an engine still uses this profile ({", ".join(sorted(held))}); stop it first')
        text = profile.text(pt.TERMS)
        pack, kept, _ = pt.build_pack.build(text.splitlines())
        if kept or (profile.root / pt.PACK).exists():
            pt.write(profile.root / pt.PACK, pack)
        pt.write(profile.root / pt.JOURNAL, json.dumps(journal + [p['entry']], ensure_ascii=False, indent=1) + '\n')
        result = 'finished'
    else:
        raise pt.Refused(f'the term list changed after an interrupted write; compare it with {PENDING} by hand')
    path.unlink()
    return result


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest='command', required=True)
    for name in ('preview', 'add', 'sources', 'revoke', 'reactivate', 'reject', 'unreject'):
        s = sub.add_parser(name)
        s.add_argument('profile', type=Path)
        if name in ('preview', 'add'):
            for kind in KINDS:
                s.add_argument('--' + kind, action='append', type=Path, default=[])
        if name in ('revoke', 'reactivate'):
            s.add_argument('source')
        if name in ('reject', 'unreject'):
            s.add_argument('word')
        if name not in ('preview', 'sources'):
            s.add_argument('--write', metavar='TOKEN')
    a = p.parse_args(argv)
    try:
        profile = pt.Profile(a.profile)
        if done := recover(profile):
            print(f'an interrupted change was {done}')
        if a.command == 'sources':
            sources, rejected = state(profile)
            for s in sources.values():
                print(f"{s['source']}  {'active ' if s['active'] else 'revoked'}  {s['kind']:<6} {len(s['supports']):>4} terms  {', '.join(s['names'])}")
            print('rejected:', ', '.join(sorted(rejected)) or '-')
            return 0
        if a.command in ('preview', 'add'):
            picked = [(k, getattr(a, k)) for k in KINDS if getattr(a, k)]
            if len(picked) != 1:
                raise pt.Refused('give one source per import: one kind, and its files')
            changes, entry, log = plan_import(profile, *picked[0])
            for r in log:
                print(f"{r['result']:<9} {r['word']:<14} {r['count']:>4}  {r['source']:<22} {r['reason']}")
        elif a.command == 'revoke':
            changes, entry = plan_revoke(profile, a.source)
        elif a.command == 'reactivate':
            changes, entry = plan_reactivate(profile, a.source)
        else:
            changes, entry = plan_reject(profile, a.word, a.command)
        before = hashlib.sha256(profile.text(pt.TERMS).encode()).hexdigest()
        after = hashlib.sha256(''.join(changes.get(pt.TERMS, profile.lines(pt.TERMS))).encode()).hexdigest()
        print(json.dumps({**entry, 'terms_before': before[:16], 'terms_after': after[:16]}, ensure_ascii=False))
        want = token(profile, entry)
        if a.command == 'preview' or not a.write:
            print(f'preview only; repeat as `{"add" if a.command == "preview" else a.command}` with --write {want}')
            return 0
        if a.write != want:
            raise pt.Refused('the profile or a source changed since the preview; preview again')
        pending = profile.root / PENDING
        pending.parent.mkdir(exist_ok=True)
        pt.write(pending, json.dumps({'entry': entry, 'before': digest(profile.text(pt.TERMS)),
                                      'after': digest(''.join(changes.get(pt.TERMS, profile.lines(pt.TERMS))))},
                                     ensure_ascii=False) + '\n')
        try:
            redeploy = profile.save(changes, entry, profile.version())
        except pt.Refused:
            # save refuses before it writes anything, so there is no change to finish later.
            pending.unlink()
            raise
        pending.unlink()
        print(f'written as {entry["id"]}; start the engine again' + (' and redeploy' if redeploy else ''))
        return 0
    except (pt.Refused, ValueError, OSError) as e:
        sys.exit(f'refused: {e}')


if __name__ == '__main__':
    sys.exit(main())
