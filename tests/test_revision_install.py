"""Uninstall keeps every file it cannot prove it wrote. Temporary sentinel files only."""
import contextlib
import io
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools import install as tool

SENTINELS = {
    'mixed-input/terms.tsv': '我的词\twodeci\t3\n',
    'mixed_terms.dict.yaml': '# hand-made dictionary\n',
    'build/mixed_terms.table.bin': 'table',
    'mixed-input/english.tsv': 'mine\n',
    'lua/mixed_split.lua': '-- someone else\n',
}


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.user, self.project = self.root / 'user', self.root / 'project'
        for p, text in {self.user / 'wanxiang.schema.yaml': 'x', self.user / 'wanxiang.userdb/1.log': 'records',
                        self.project / 'lua/mixed_split.lua': 'lua', self.project / 'private/english.tsv': 'e',
                        self.project / 'lua/mixed_hooks.lua': 'hooks', self.project / 'lua/mixed_recent.lua': 'recent',
                        self.project / 'lua/mixed_revise_menu.lua': 'menu',
                        self.project / 'lua/mixed_emoji.lua': 'emoji',
                        self.project / 'lua/mixed_voice.lua': 'voice',
                        self.project / 'lua/mixed_rank.lua': 'rank', self.project / 'private/sentence.model': 'model',
                        self.project / 'data/segment.params': 'params',
                        self.project / 'target/release' / tool.NATIVE: 'dll',
                        self.project / 'private/pinyin.tsv': 'p',
                        self.project / 'data/mixed_birds.dict.yaml': 'birds',
                        self.root / 'terms.tsv': '云翎\tyunling\t2\n'}.items():
            self.put(p, text)
        self.terms = self.root / 'terms.tsv'
        patcher = mock.patch.object(tool, 'PROJECT', self.project)
        patcher.start()
        self.addCleanup(patcher.stop)

    @staticmethod
    def put(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding='utf-8', newline='\n')

    def files(self):
        return {p.relative_to(self.user).as_posix(): p.read_bytes() for p in self.user.rglob('*') if p.is_file()}

    def run_quiet(self, f, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            result = f(*args)
        return result, out.getvalue() + err.getvalue()


class NoMarkerTest(Base):
    def test_without_marker_nothing_is_removed(self):
        for name, text in SENTINELS.items():
            self.put(self.user / name, text)
        before = self.files()
        for _ in range(2):
            code, said = self.run_quiet(tool.uninstall, self.user)
            self.assertEqual(code, 0)
            self.assertEqual(self.files(), before)
            for name in SENTINELS:
                self.assertIn(name, said)

    def test_files_equal_to_ours_without_marker_are_kept(self):
        # A copy someone made by hand is not ours, even with the same bytes.
        self.put(self.user / 'mixed-input/pinyin.tsv', 'p')
        before = self.files()
        self.run_quiet(tool.uninstall, self.user)
        self.assertEqual(self.files(), before)


class OwnershipTest(Base):
    def install(self, terms=True):
        self.run_quiet(tool.install, self.user, self.terms if terms else None)
        self.put(self.user / tool.TABLE, 'compiled')

    def test_round_trip_and_repeated_uninstall(self):
        before = self.files()
        self.install()
        self.assertIn('mixed-input/terms.tsv', (self.user / tool.MANIFEST).read_text(encoding='utf-8'))
        for _ in range(3):
            code, _ = self.run_quiet(tool.uninstall, self.user)
            self.assertEqual(code, 0)
            self.assertEqual(self.files(), before)

    def test_upgrade_refuses_edited_or_unmanaged_files(self):
        self.install()
        self.put(self.user / 'mixed-input/terms.tsv', 'Edited\tedited\t1\n')
        before = self.files()
        with self.assertRaises(SystemExit):
            self.run_quiet(tool.install, self.user, self.terms)
        self.assertEqual(self.files(), before)

    def test_windows_stops_on_edited_plugin_even_without_a_manifest(self):
        # Only the Windows host is absent: run the packaged entry point and real file operations.
        with mock.patch.dict(sys.modules, {'winreg': mock.Mock(), 'install': tool}), \
                mock.patch.object(sys, 'path', sys.path.copy()):
            from windows import setup
        self.install()
        name = 'lua/mixed_split.lua'
        self.put(self.user / name, '-- my changes')
        with mock.patch.object(setup, 'APP', self.project), \
                mock.patch.object(sys, 'argv', ['setup.py', 'install']), \
                mock.patch.dict(setup.os.environ, LOCALAPPDATA=str(self.root / 'local')), \
                mock.patch.object(setup, 'find_weasel', return_value=(self.root, True)), \
                mock.patch.object(setup, 'user_dir', return_value=self.user), \
                mock.patch.object(setup, 'stop'), mock.patch.object(setup, 'start') as start, \
                mock.patch.object(setup, 'deploy') as deploy:
            for legacy in (False, True):
                if legacy:
                    (self.user / tool.MANIFEST).unlink()
                before = self.files()
                conflict = 'Unmanaged or edited' if legacy else name
                with self.subTest(legacy=legacy), self.assertRaisesRegex(SystemExit, conflict):
                    self.run_quiet(setup.main)
                self.assertEqual(self.files(), before)
            deploy.assert_not_called()
            self.assertEqual(start.call_count, 2)

    def test_upgrade_does_not_enable_an_unrelated_dictionary(self):
        self.install(terms=False)
        self.put(self.user / 'mixed_terms.dict.yaml', '# hand-made dictionary\n')
        self.run_quiet(tool.install, self.user)
        text = (self.user / tool.CUSTOM).read_text(encoding='utf-8')
        self.assertNotIn('translator/packs/@next: mixed_terms', text)
        self.assertIn('translator/packs/@before 0: mixed_birds', text)

    def test_bad_terms_or_unrelated_manifest_are_not_overwritten(self):
        self.put(self.terms, 'UI\tui\t1\n')
        before = self.files()
        with self.assertRaisesRegex(SystemExit, 'line 1'):
            self.run_quiet(tool.install, self.user, self.terms)
        self.assertEqual(before, self.files())
        self.put(self.user / tool.MANIFEST, 'user owned')
        before = self.files()
        for f in (tool.install, tool.uninstall):
            with self.assertRaises(SystemExit):
                self.run_quiet(f, self.user)
            self.assertEqual(before, self.files())

    def test_files_edited_after_install_are_kept(self):
        before = self.files()
        self.install()
        self.put(self.user / 'mixed-input/terms.tsv', '云翎\tyunling\t2\n我加的\twojiade\t1\n')
        self.put(self.user / 'mixed_terms.dict.yaml', '# edited\n')
        self.put(self.user / 'lua/mixed_revise_menu.lua', '-- edited\n')
        code, said = self.run_quiet(tool.uninstall, self.user)
        self.assertEqual(code, 0)
        left = {n: d for n, d in self.files().items() if n not in before}
        self.assertEqual(sorted(left), ['build/mixed_terms.table.bin', 'lua/mixed_revise_menu.lua',
                                        'mixed-input/terms.tsv', 'mixed_terms.dict.yaml'])
        self.assertIn('我加的', left['mixed-input/terms.tsv'].decode())
        self.assertIn('mixed-input/terms.tsv', said)
        self.assertNotIn(tool.BEGIN, (self.user / tool.CUSTOM).read_text(encoding='utf-8')
                         if (self.user / tool.CUSTOM).exists() else '')

    def test_retry_after_a_file_was_in_use(self):
        before = self.files()
        self.install()
        real = Path.unlink

        def busy(path, *args, **kwargs):
            if path.name == tool.NATIVE:
                raise PermissionError(path)
            return real(path, *args, **kwargs)

        with mock.patch.object(Path, 'unlink', busy):
            code, said = self.run_quiet(tool.uninstall, self.user)
        self.assertEqual(code, 1)
        self.assertIn(tool.NATIVE, said)
        self.assertEqual(set(self.files()) - set(before),
                         {'mixed-input/installed.tsv', f'mixed-input/{tool.NATIVE}'})
        code, _ = self.run_quiet(tool.uninstall, self.user)
        self.assertEqual(code, 0)
        self.assertEqual(self.files(), before)

    def test_interrupted_upgrade_restores_previous_version_before_uninstall(self):
        before = self.files()
        self.install()
        installed = self.files()
        self.put(self.project / 'lua/mixed_split.lua', 'lua v2')
        self.put(self.project / 'target/release' / tool.NATIVE, 'dll v2')
        real = shutil.copyfile

        def busy(src, dst, *args, **kwargs):
            if Path(dst).name == tool.NATIVE:
                raise PermissionError(dst)
            return real(src, dst, *args, **kwargs)

        with mock.patch.object(tool.shutil, 'copyfile', busy), self.assertRaises(SystemExit):
            self.run_quiet(tool.install, self.user)
        self.assertEqual(self.files(), installed)
        code, said = self.run_quiet(tool.uninstall, self.user)
        self.assertEqual(code, 0, said)
        self.assertEqual(self.files(), before)

    def test_first_install_rolls_back_after_writing_the_dictionary(self):
        custom = self.user / tool.CUSTOM
        custom.write_bytes(b'patch:\r\n  menu/page_size: 9\r\n')
        before = self.files()
        real = tool.os.replace

        def fail_config(src, dst):
            if dst == custom:
                self.assertTrue((self.user / 'mixed_terms.dict.yaml').exists())
                raise OSError('disk full')
            return real(src, dst)

        with mock.patch.object(tool.os, 'replace', fail_config), self.assertRaisesRegex(OSError, 'disk full'):
            self.run_quiet(tool.install, self.user, self.terms)
        self.assertEqual(self.files(), before)
        self.assertEqual({p.name for p in self.user.iterdir() if p.is_dir()}, {'wanxiang.userdb'})
        self.install()

    def test_failed_final_manifest_restores_config_terms_and_original_manifest(self):
        self.install()
        self.put(self.terms, '星河\txinghe\t3\n')
        self.put(self.project / 'lua/mixed_split.lua', 'lua v2')
        custom = self.user / tool.CUSTOM
        custom.write_bytes(custom.read_bytes().replace(b'\n', b'\r\n') + b'  menu/page_size: 8')
        before = self.files()
        real = tool.os.replace
        manifests = 0

        def fail_final(src, dst):
            nonlocal manifests
            if dst == self.user / tool.MANIFEST:
                manifests += 1
                if manifests == 2:
                    self.assertNotEqual(custom.read_bytes(), before[tool.CUSTOM])
                    raise OSError('manifest write failed')
            return real(src, dst)

        with mock.patch.object(tool.os, 'replace', fail_final), self.assertRaisesRegex(OSError, 'manifest write'):
            self.run_quiet(tool.install, self.user, self.terms)
        self.assertEqual(self.files(), before)
        self.install()
        self.assertEqual((self.user / 'mixed-input/terms.tsv').read_bytes(), self.terms.read_bytes())

    def test_blocked_rollback_keeps_the_unrestored_file_and_reports_where(self):
        self.install()
        name = 'lua/mixed_split.lua'
        self.put(self.project / name, 'lua v2')
        before = self.files()
        real = tool.os.replace

        def fail_then_lock(src, dst):
            if dst == self.user / tool.CUSTOM:
                raise OSError('config write failed')
            if dst == self.user / name and dst.read_bytes() == b'lua v2':
                raise PermissionError('file locked')
            return real(src, dst)

        with mock.patch.object(tool.os, 'replace', fail_then_lock), self.assertRaises(SystemExit) as error:
            self.run_quiet(tool.install, self.user)
        recovery, = self.user.glob('.mixed-install-*')
        self.assertIn(str(recovery), str(error.exception))
        self.assertEqual((recovery / 'originals' / name).read_bytes(), before[name])
        self.assertEqual((self.user / tool.MANIFEST).read_bytes(), before[tool.MANIFEST])

    def test_upgrade_after_a_failed_one_finishes(self):
        self.install()
        self.put(self.project / 'target/release' / tool.NATIVE, 'dll v2')
        with mock.patch.object(tool.shutil, 'copyfile', side_effect=PermissionError), \
                self.assertRaises(SystemExit):
            self.run_quiet(tool.install, self.user)
        self.run_quiet(tool.install, self.user)
        self.assertEqual((self.user / 'mixed-input' / tool.NATIVE).read_text(), 'dll v2')
        listed = tool.read_manifest(self.user)
        self.assertEqual(len(listed[f'mixed-input/{tool.NATIVE}']), 1)

    def test_install_made_before_the_list_existed(self):
        before = self.files()
        self.install()
        (self.user / tool.MANIFEST).unlink()
        code, said = self.run_quiet(tool.uninstall, self.user)
        self.assertEqual(code, 0)
        left = sorted(n for n in self.files() if n not in before)
        # Plugin files equal to this checkout go; the terms and their dictionary stay, named.
        self.assertEqual(left, ['build/mixed_terms.table.bin', 'mixed-input/terms.tsv', 'mixed_terms.dict.yaml'])
        self.assertIn('mixed-input/terms.tsv', said)


if __name__ == '__main__':
    unittest.main()
