"""Build english.tsv (word, count) from Wanxiang's dicts/en.dict.yaml (CC BY 4.0).

Keeps ASCII words of 1 to 24 letters. Spelling variants that differ only in case stay
as separate rows so the decoder can pick the casing; counts of identical rows are summed.

--terms adds term lists, one word per line, such as the MIT-licensed software term lists
of cspell-dicts. A listed spelling wins the casing of its key: it gets a count one above
the most frequent variant, and at least --term-count as a domain prior.

--spelling takes data/tech_names.txt. It only decides the casing of words that are already
there: the listed spelling gets the counts of all variants. The splitter weighs a word by
that sum, so where a sentence is split does not change. Two-letter names are left alone,
because for those the splitter treats capitals differently.
"""
import argparse
from collections import Counter, defaultdict
from pathlib import Path

# Also ordinary words; typing "led" must not give LED.
ORDINARY = {'bert', 'gan', 'lan', 'led', 'nat', 'rag', 'raid'}


def casing(w):
    """Prefer JSON over json and Docker over docker, but filename over fileName."""
    return w.isupper(), w[0].isupper(), w.islower()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('dict', type=Path, help='rime-wanxiang dicts/en.dict.yaml')
    p.add_argument('--terms', type=Path, nargs='*', default=[])
    p.add_argument('--term-count', type=int, default=2000)
    p.add_argument('--spelling', type=Path)
    p.add_argument('--out', type=Path, default=Path('private/english.tsv'))
    args = p.parse_args()
    counts = Counter()
    body = args.dict.read_text(encoding='utf-8').split('\n...\n', 1)[1]
    for line in body.splitlines():
        parts = line.split('\t')
        if len(parts) != 3 or line.startswith('#'):
            continue
        word, code, count = parts
        if word.isascii() and word.isalpha() and len(word) <= 24 and code.lower() == word.lower():
            counts[word] += int(count)
    variants = defaultdict(list)
    for w in counts:
        variants[w.lower()].append(w)
    listed = {}
    for path in args.terms:
        for line in path.read_text(encoding='utf-8').splitlines():
            w = line.strip()
            if w.isascii() and w.isalpha() and 2 <= len(w) <= 24:
                listed[w.lower()] = max(listed.get(w.lower(), w), w, key=casing)
    for key, w in listed.items():
        known = max(variants[key], key=counts.__getitem__, default=w)
        if known.isupper():
            w = known  # A lowercase listing such as "api" does not undo the usual "API".
        counts[w] = max(counts[known] + 1, args.term_count)
    if args.spelling:
        variants = defaultdict(list)
        for w in counts:
            variants[w.lower()].append(w)
        for line in args.spelling.read_text(encoding='utf-8').splitlines():
            w = line.split('\t')[0]
            if len(w) > 2 and w.lower() in variants and w.lower() not in ORDINARY:
                counts[w] = sum(counts.pop(v) for v in variants[w.lower()])
                variants[w.lower()] = [w]  # A name listed twice keeps its count; the last spelling wins.
    if args.out.exists():
        raise SystemExit(f'{args.out} exists')
    args.out.write_text(''.join(f'{w}\t{n}\n' for w, n in sorted(counts.items())),
                        encoding='utf-8', newline='\n')
    print(len(counts), 'words')


if __name__ == '__main__':
    main()
