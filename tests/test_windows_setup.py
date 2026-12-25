"""The file handling of the two Windows installers, with the registry module stubbed out."""
import contextlib
import errno
import hashlib
import importlib.util
import io
import os
import shutil
import sys
import tarfile
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]


def load(path, name):
    spec = importlib.util.spec_from_file_location(name, ROOT / path)
    module = importlib.util.module_from_spec(spec)
    with mock.patch.dict(sys.modules, winreg=types.ModuleType('winreg')), mock.patch.object(sys, 'path', sys.path[:]):
        spec.loader.exec_module(module)
    return module


class WindowsSetupTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        output = contextlib.redirect_stdout(io.StringIO())
        output.__enter__()
        self.addCleanup(output.__exit__, None, None, None)

    def files(self, root):
        return {p.relative_to(root).as_posix(): p.read_text(encoding='utf-8')
                for p in root.rglob('*') if p.is_file()}

    def test_an_interrupted_wanxiang_copy_is_finished_by_the_next_run(self):
        bundled = {'default.yaml': 'bundled default', 'dicts/base.dict.yaml': 'bundled words',
                   'wanxiang.schema.yaml': 'bundled schema', 'wanxiang_algebra.yaml': 'bundled algebra'}
        for name, text in bundled.items():
            path = self.root / 'app/wanxiang' / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding='utf-8')
        setup = load('windows/setup.py', 'rime_flow_windows_setup')
        copyfile = shutil.copyfile
        for stop_at in range(1, 4):
            with self.subTest(stop_at=stop_at), mock.patch.object(setup, 'APP', self.root / 'app'):
                user = self.root / f'user{stop_at}'
                user.mkdir()
                (user / 'default.yaml').write_text('my own', encoding='utf-8')
                calls = 0

                def disk_full(source, target):
                    nonlocal calls
                    calls += 1
                    if calls == stop_at:
                        Path(target).write_text('bund', encoding='utf-8')
                        raise OSError(errno.ENOSPC, 'disk full')
                    return copyfile(source, target)

                with mock.patch.object(shutil, 'copyfile', disk_full), self.assertRaises(OSError):
                    setup.add_wanxiang(user)
                # main() adds Wanxiang only when the schema is missing.
                self.assertFalse((user / 'wanxiang.schema.yaml').exists())
                setup.add_wanxiang(user)
                self.assertEqual(self.files(user), {**bundled, 'default.yaml': 'my own'})

    def test_an_interrupted_model_move_is_not_taken_for_a_model(self):
        with mock.patch.dict(os.environ, LOCALAPPDATA=str(self.root / 'local')):
            voice = load('voice/windows/install.py', 'rime_flow_voice_install')
        archive = self.root / 'model.tar.bz2'
        with tarfile.open(archive, 'w:bz2') as tar:
            for name in ('encoder.onnx', 'tokens.txt', 'unrelated.wav'):
                member = tarfile.TarInfo(f'{voice.MODEL}/{name}')
                member.size = len(name)
                tar.addfile(member, io.BytesIO(name.encode()))
        voice.MODEL_SHA256 = hashlib.sha256(archive.read_bytes()).hexdigest()

        def half_a_copy(source, target, **_):
            Path(target).mkdir()
            (Path(target) / 'encoder.onnx').write_text('enc', encoding='utf-8')
            raise OSError(errno.ENOSPC, 'disk full')

        # The temporary directory is on another drive, so moving means copying.
        with mock.patch.object(os, 'rename', side_effect=OSError(errno.EXDEV, 'other drive')), \
                mock.patch.object(shutil, 'copytree', half_a_copy), self.assertRaises(OSError):
            voice.fetch_model(archive)
        self.assertFalse(voice.MODEL_DIR.exists())
        voice.fetch_model(archive)
        self.assertEqual(self.files(voice.LOCAL), {'voice-model/encoder.onnx': 'encoder.onnx',
                                                   'voice-model/tokens.txt': 'tokens.txt'})


if __name__ == '__main__':
    unittest.main()
