"""Checks macOS speech in a real Rime engine without a microphone: Squirrel's librime and Lua run
lua/mixed_voice.lua and the plugin, which talk over a socket to the real agent (voice/macos);
only the speech core is a script.

    python3 -B eval/voice_rime_macos.py --lib .../Squirrel.app/Contents/Frameworks/librime.1.dylib \\
        --shared .../Squirrel.app/Contents/SharedSupport --env .work/env/sq-nightly

Works on a copy of a deployed Wanxiang directory and a temporary home, so the real socket,
~/Library/Rime and any running agent are not touched. Build the plugin (macos/build.sh) and
the agent (cargo build --release in voice/macos) first.
"""
import argparse
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'eval'))
sys.path.insert(0, str(ROOT))
from revision_rime import RELEASE, Rime  # noqa: E402
from tools.install import plan  # noqa: E402
from workspace import install, private_copy  # noqa: E402

ALT_R, SHIFT_L = 0xffea, 0xffe1
SOCKET = 'Library/Application Support/rime-flow/voice/agent.sock'
# Answers start with a recording and stop with a sentence and its pieces; logs what it got.
CORE = r'''#!/usr/bin/env python3
import os, sys
log = open(os.environ['RFV_CORE_LOG'], 'a', buffering=1)
print('ready\t0\t', flush=True)
for line in sys.stdin:
    log.write(line)
    verb, sid = (line.rstrip('\n').split('\t') + ['0'])[:2]
    if verb == 'start':
        print(f'recording\t{sid}\t', flush=True)
    elif verb == 'stop':
        print(f'final\t{sid}\t帮我 check 一下', flush=True)
        print(f'choices\t{sid}\t帮我\t \tcheck\x1fCheck\t \t一下', flush=True)
'''

failed = 0


def check(name, ok, **detail):
    global failed
    failed += not ok
    print('ok  ' if ok else 'FAIL', name, '' if ok else detail)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--lib', type=Path, required=True)
    p.add_argument('--shared', type=Path, required=True)
    p.add_argument('--env', type=Path, required=True)
    p.add_argument('--agent', type=Path, default=ROOT / 'voice/macos/target/release/rime-flow-voice-macos')
    args = p.parse_args()
    # A short path: a socket's must stay under 104 bytes.
    home = Path(tempfile.mkdtemp(prefix='rfv-', dir='/tmp'))
    core, log = home / 'core.py', home / 'core.log'
    core.write_text(CORE, encoding='utf-8')
    core.chmod(0o755)
    log.write_text('')
    socket = home / SOCKET
    agent = subprocess.Popen([args.agent, '--core', core, '--model', home, '--socket', socket],
                             stderr=subprocess.DEVNULL, env={**os.environ, 'RFV_CORE_LOG': str(log)})
    for _ in range(100):
        if socket.exists():
            break
        time.sleep(0.05)
    os.environ['HOME'] = str(home)  # the plugin looks for the agent under $HOME
    with private_copy(args.env) as root:
        install(root, 'lua_translator@*mixed_split', plan(None))
        rime = Rime(args.lib, root, args.shared, log_level=3)
        rime.deploy()
        sid = rime.session()
        api = rime.api

        def press(code, mask=0):
            return bool(api.process_key(sid, code, mask))

        def view():
            ctx = rime.context(sid) or {}
            return ctx.get('input'), ctx.get('preedit'), ctx.get('candidates'), ctx.get('highlighted')

        def got():
            return log.read_text(encoding='utf-8').splitlines()

        check('trigger press is taken', press(ALT_R))
        check('listening shows, input stays empty', view()[:2] == ('', '正在听…'), view=view())
        check('release is taken', press(ALT_R, RELEASE))
        check('the sentence is the one candidate', view() == ('', '帮我 check 一下', ['帮我 check 一下'], 0),
              view=view())
        check('a Shift tap is kept from Rime', press(SHIFT_L) and press(SHIFT_L, RELEASE)
              and not api.get_option(sid, b'ascii_mode'))
        press(0xff53)
        check('Right picks the first word', view()[1:3] == ('〔帮我〕 check 一下', ['帮我']), view=view())
        press(0xff53)
        press(ord('2'))
        check('a digit replaces the word', view()[1:] == ('帮我 〔Check〕 一下', ['check', 'Check'], 1),
              view=view())
        press(0xff0d)
        check('Return commits the edited sentence once', rime.commit(sid) == '帮我 Check 一下'
              and not view()[2], view=view())
        check('the core saw start, stop and accept', got() == ['start\t1', 'stop\t1', 'accept\t1\t帮我 Check 一下'],
              got=got())

        press(ALT_R)
        press(ALT_R, RELEASE)
        # Squirrel on focus loss: commit whatever the raw input is, then clear the composition.
        left = (api.get_input(sid) or b'').decode()
        api.clear_composition(sid)
        check('focus loss commits nothing and rejects', left == '' and got()[-1] == 'reject\t2', got=got()[-1:])

        press(ALT_R)
        press(ALT_R, RELEASE)
        typed = press(ord('a'))
        check('typing on drops the sentence and the key types', typed and view()[0] == 'a'
              and got()[-1] == 'reject\t3', view=view(), got=got()[-1:])
        api.clear_composition(sid)

        for ch in 'ni':
            press(ord(ch))
        before = len(got())
        check('right Option while typing pinyin is not taken', not press(ALT_R) and not press(ALT_R, RELEASE)
              and len(got()) == before, got=got()[before:])
        api.clear_composition(sid)

        agent.terminate()
        agent.wait()
        check('without the agent right Option goes to the app', not press(ALT_R) and not press(ALT_R, RELEASE))
        sys.stdout.flush()
        os._exit(1 if failed else 0)  # librime with Lua does not always survive shutdown


if __name__ == '__main__':
    main()
