"""Character error rate of the voice core on quiet, noisy speech, to judge input enhancement.

    python3 -B eval/voice_noise.py --core voice/core/target/release/rime-flow-voice \\
        --model DIR --sentences S.tsv --wav DIR --out DIR [--rime DIR] [--seeds N] [-- CORE ARGS...]

S.tsv holds `name<TAB>reference`; DIR/name.wav are clean 16 kHz mono recordings. Each is scaled
to a quiet talker's level (-34 dBFS RMS over speech, as measured in an airport lounge), then
mixed with a deterministic noise at a given SNR and followed by 600 ms of noise alone, released
at the end of speech. Noises: `pink` (a steady hum like air conditioning) and `babble` (five
other sentences of the set at once, like people talking nearby), each drawn N times. Arguments after `--` go to the
core, for example `--enhance`. Prints CER per condition and the mean wait after release.
"""
import argparse
import array
import math
import random
import re
import subprocess
import sys
import wave
from pathlib import Path

RATE = 16000
LEVEL = -34.0
TAIL = 600
CONDITIONS = [('quiet', None, None), ('pink', 'pink', 10), ('pink', 'pink', 5),
              ('babble', 'babble', 10), ('babble', 'babble', 5)]


def read(path):
    with wave.open(str(path)) as w:
        assert w.getframerate() == RATE and w.getnchannels() == 1 and w.getsampwidth() == 2
        return [x / 32768 for x in array.array('h', w.readframes(w.getnframes()))]


def write(path, samples):
    with wave.open(str(path), 'wb') as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(array.array('h', (max(-32768, min(32767, round(x * 32768))) for x in samples)).tobytes())


def rms(samples):
    return math.sqrt(sum(x * x for x in samples) / max(len(samples), 1))


def speech_rms(samples):
    """RMS over the 20 ms frames that carry speech: the loudest half."""
    frames = sorted((rms(samples[i:i + 320]) for i in range(0, len(samples) - 320, 320)), reverse=True)
    top = frames[:max(len(frames) // 2, 1)]
    return math.sqrt(sum(f * f for f in top) / len(top))


def pink(n, rng):
    # Paul Kellet's economy filter over white noise.
    b0 = b1 = b2 = 0.0
    out = []
    for _ in range(n):
        w = rng.uniform(-1, 1)
        b0 = 0.99765 * b0 + w * 0.0990460
        b1 = 0.96300 * b1 + w * 0.2965164
        b2 = 0.57000 * b2 + w * 1.0526913
        out.append(b0 + b1 + b2 + w * 0.1848)
    return out


def babble(n, others, rng):
    out = [0.0] * n
    for voice in rng.sample(others, min(5, len(others))):
        level = max(speech_rms(voice), 1e-6)
        voice = [x / level for x in voice]
        start = rng.randrange(len(voice))
        for i in range(n):
            out[i] += voice[(start + i) % len(voice)]
    return out


def normalize(text):
    return re.sub(r'[\s\W_]+', '', text.lower())


def distance(a, b):
    row = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        prev, row[0] = row[0], i
        for j, y in enumerate(b, 1):
            prev, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, prev + (x != y))
    return row[-1]


def main():
    argv = sys.argv[1:]
    extra = argv[argv.index('--') + 1:] if '--' in argv else []
    argv = argv[:argv.index('--')] if '--' in argv else argv
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for flag in ('--core', '--model', '--sentences', '--wav', '--out'):
        p.add_argument(flag, type=Path, required=True)
    p.add_argument('--rime', type=Path)
    p.add_argument('--seeds', type=int, default=1, help='noise draws per sentence')
    args = p.parse_args(argv)
    refs = dict(line.split('\t', 1) for line in args.sentences.read_text(encoding='utf-8').splitlines() if line)
    clean = {name: read(args.wav / f'{name}.wav') for name in refs}
    args.out.mkdir(parents=True, exist_ok=True)
    for label, kind, snr in CONDITIONS:
        files = []
        for seed, (name, voice) in ((s, item) for s in range(args.seeds) for item in clean.items()):
            if seed and not kind:
                continue
            rng = random.Random(f'{name}/{kind}/{snr}/{seed}')
            gain = 10 ** (LEVEL / 20) / max(speech_rms(voice), 1e-6)
            voice = [x * gain for x in voice] + [0.0] * (TAIL * 16)
            if kind:
                noise = pink(len(voice), rng) if kind == 'pink' else babble(
                    len(voice), [v for k, v in clean.items() if k != name], rng)
                scale = 10 ** ((LEVEL - snr) / 20) / max(rms(noise), 1e-9)
                voice = [v + n * scale for v, n in zip(voice, noise)]
            path = args.out / f'{label}{snr or ""}-{seed}-{name}.wav'
            write(path, voice)
            files.append((name, path))
        command = [args.core, '--model', args.model, '--early', str(TAIL), *extra]
        if args.rime:
            command += ['--rime', args.rime]
        out = subprocess.run([*command, '--wav', *[f for _, f in files]], check=True,
                             capture_output=True, text=True).stdout.splitlines()
        chars = sum(len(normalize(refs[name])) for name, _ in files)
        errors, waits, wrong = 0, [], 0
        for (name, _), line in zip(files, out):
            _, waited, text = line.split('\t')[:3]
            e = distance(normalize(refs[name]), normalize(text))
            errors += e
            wrong += e > 0
            waits.append(int(waited))
        title = f'{label} {snr} dB' if snr else f'{label} (no noise)'
        print(f'{title:16} CER {100 * errors / chars:5.1f}%  wrong {wrong:2}/{len(files)}  '
              f'wait {sum(waits) / len(waits):4.0f} ms')


if __name__ == '__main__':
    main()
