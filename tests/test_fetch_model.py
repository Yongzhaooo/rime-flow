"""voice/fetch_model.sh with a small local archive in place of the download."""
import io
import os
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / 'voice/fetch_model.sh'
NAME = 'sherpa-onnx-x-asr-480ms-streaming-zipformer-transducer-zh-en-punct-int8-2026-06-05'
FILES = ('encoder.int8.onnx', 'decoder.onnx', 'joiner.int8.onnx', 'tokens.txt', 'bpe.model', 'README.md')


@unittest.skipIf(sys.platform == 'win32', 'Windows uses voice/windows/install.py')
class FetchModelTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.target = self.root / 'share/voice-model'
        (self.root / 'bin').mkdir()
        (self.root / 'tmp').mkdir()
        self.stub('curl', 'while [ "$1" != -o ]; do shift; done; cp "$ARCHIVE" "$2"')
        self.stub('sha256sum', 'cat >/dev/null; exit "$SUM_STATUS"')

    def stub(self, name, body):
        path = self.root / 'bin' / name
        path.write_text(f'#!/bin/sh\n{body}\n', encoding='utf-8')
        path.chmod(0o755)

    def fetch(self, files=FILES, sum_status=0):
        archive = self.root / 'model.tar.bz2'
        with tarfile.open(archive, 'w:bz2') as tar:
            for name in (*files, 'test_wavs/0.wav'):
                info = tarfile.TarInfo(f'{NAME}/{name}')
                info.size = len(name)
                tar.addfile(info, io.BytesIO(name.encode()))
        env = {**os.environ, 'PATH': f'{self.root / "bin"}{os.pathsep}{os.environ["PATH"]}',
               'TMPDIR': str(self.root / 'tmp'), 'ARCHIVE': str(archive), 'SUM_STATUS': str(sum_status)}
        return subprocess.run(['bash', str(SCRIPT), str(self.target)], env=env, capture_output=True,
                              text=True, encoding='utf-8')

    def leftovers(self):
        parent = self.target.parent
        return [*(self.root / 'tmp').iterdir(), *(parent.iterdir() if parent.exists() else ())]

    def test_complete_model_is_installed_once(self):
        result = self.fetch()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual({p.name for p in self.target.iterdir()}, set(FILES))
        self.assertEqual(self.leftovers(), [self.target])
        plain = self.root / 'plain'
        plain.mkdir()
        self.assertEqual(self.target.stat().st_mode, plain.stat().st_mode)

        again = self.fetch()
        self.assertEqual(again.returncode, 1)
        self.assertIn('already exists', again.stderr)

    def test_failed_copy_leaves_nothing_and_can_be_repeated(self):
        self.assertNotEqual(self.fetch([f for f in FILES if f != 'bpe.model']).returncode, 0)
        self.assertEqual(self.leftovers(), [])
        result = self.fetch()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_wrong_checksum_installs_nothing(self):
        self.assertNotEqual(self.fetch(sum_status=1).returncode, 0)
        self.assertEqual(self.leftovers(), [])


if __name__ == '__main__':
    unittest.main()
