import contextlib
import errno
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools import install as tool

BUSY = ('patch:\n  translator/packs/+:\n    - mspy_import\n'
        '  engine/translators/@before 0: lua_translator@*english_typo\n')


class InstallTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.user, project = root / 'user', root / 'project'
        for p, text in {self.user / 'wanxiang.schema.yaml': 'x', self.user / 'lua/mine.lua': 'mine',
                        self.user / 'wanxiang.userdb/1.log': 'records', project / 'lua/mixed_split.lua': 'lua',
                        project / 'lua/mixed_hooks.lua': 'hooks', project / 'lua/mixed_recent.lua': 'recent',
                        project / 'lua/mixed_revise_menu.lua': 'menu',
                        project / 'lua/mixed_emoji.lua': 'emoji', project / 'lua/mixed_voice.lua': 'voice',
                        project / 'lua/mixed_rank.lua': 'rank', project / 'private/sentence.model': 'model',
                        project / 'data/segment.params': 'params',
                        project / 'target/release' / tool.NATIVE: 'dll', project / 'private/english.tsv': 'e',
                        project / 'private/pinyin.tsv': 'p',
                        project / 'data/mixed_birds.dict.yaml': 'birds', root / 'terms.tsv': '云翎\tyunling\t2\nherdr\therdr\t1\n'}.items():
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text, encoding='utf-8', newline='\n')
        self.terms = root / 'terms.tsv'
        patcher = mock.patch.object(tool, 'PROJECT', project)
        patcher.start()
        self.addCleanup(patcher.stop)

    def files(self):
        return {p.relative_to(self.user).as_posix(): p.read_bytes() for p in self.user.rglob('*') if p.is_file()}

    def quiet(self, f, *args):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return f(*args)

    def test_round_trip_restores_every_byte(self):
        for custom in (None, BUSY, BUSY.replace('\n', '\r\n'), BUSY.rstrip('\n') + '\n'):
            with self.subTest(custom=custom):
                path = self.user / tool.CUSTOM
                path.unlink(missing_ok=True)
                (self.user / (tool.CUSTOM + '.before-mixed-input')).unlink(missing_ok=True)
                if custom:
                    path.write_bytes(custom.encode())
                before = self.files()
                self.quiet(tool.install, self.user, self.terms)
                during = self.files()
                self.assertEqual(during['lua/mixed_revise_menu.lua'], b'menu')
                self.assertNotIn(b'revise_fast_menu', during[tool.CUSTOM])
                self.assertIn('translator/packs/@next: mixed_terms', during[tool.CUSTOM].decode())
                self.assertIn('云翎\tyún líng', during['mixed_terms.dict.yaml'].decode())
                self.assertTrue(all(during[n] == data for n, data in before.items() if n != tool.CUSTOM))
                self.assertEqual(self.quiet(tool.uninstall, self.user), 0)
                after = self.files()
                after.pop(tool.CUSTOM + '.before-mixed-input', None)
                self.assertEqual(after, before)

    def test_refusals_change_nothing(self):
        for custom in ('patch:\n    deep: 1\n', 'other: 1\npatch:\n  a: 1\n', 'patch:\n  switches/@next: {}\n',
                       BUSY + '  engine/processors/@before 0: a\n  engine/processors/@before 1: b\n',
                       BUSY + tool.BEGIN):
            (self.user / tool.CUSTOM).write_bytes(custom.encode())
            before = self.files()
            with self.assertRaises(SystemExit):
                self.quiet(tool.install, self.user, self.terms)
            self.assertEqual(self.files(), before)
        (self.user / tool.CUSTOM).write_bytes(BUSY.encode())
        (self.user / 'lua/mixed_split.lua').write_text('someone else')
        before = self.files()
        with self.assertRaises(SystemExit):
            self.quiet(tool.install, self.user)
        self.quiet(tool.uninstall, self.user)
        self.assertEqual(self.files(), before)

    def test_existing_first_processor_survives_upgrade_and_uninstall(self):
        custom = BUSY + '  engine/processors/@before 0: lua_processor@*slash_direct\n'
        path = self.user / tool.CUSTOM
        path.write_bytes(custom.encode())
        for _ in range(2):
            self.quiet(tool.install, self.user)
            text = path.read_text(encoding='utf-8')
            self.assertTrue(text.startswith(custom))
            self.assertEqual(text.count('engine/processors/@before 0:'), 1)
            self.assertIn('engine/processors/@before 1: lua_processor@*mixed_hooks*P', text)
        self.assertEqual(self.quiet(tool.uninstall, self.user), 0)
        self.assertEqual(path.read_bytes(), custom.encode())

    def test_upgrade_replaces_the_plugin_and_keeps_terms(self):
        (self.user / tool.CUSTOM).write_bytes(BUSY.encode())
        self.quiet(tool.install, self.user, self.terms)
        first = self.files()
        (tool.PROJECT / 'lua/mixed_split.lua').write_text('newer')
        self.quiet(tool.install, self.user)
        # The list of installed files changes with the new script's checksum.
        first.pop(tool.MANIFEST)
        after = self.files()
        after.pop(tool.MANIFEST)
        self.assertEqual(after, {**first, 'lua/mixed_split.lua': b'newer'})
        self.quiet(tool.uninstall, self.user)
        self.assertEqual((self.user / tool.CUSTOM).read_bytes().decode(), BUSY)

    def test_upgrade_adds_and_updates_revision_menu(self):
        name = 'lua/mixed_revise_menu.lua'
        before = self.files()
        old = tool.plan(None)
        del old[name]
        with mock.patch.object(tool, 'plan', return_value=old):
            self.quiet(tool.install, self.user)
        for version in (b'menu', b'menu v2'):
            (tool.PROJECT / name).write_bytes(version)
            self.quiet(tool.install, self.user)
            self.assertEqual((self.user / name).read_bytes(), version)
            self.assertEqual(tool.read_manifest(self.user)[name], {tool.digest(tool.PROJECT / name)})
        self.assertEqual(self.quiet(tool.uninstall, self.user), 0)
        self.assertEqual(self.files(), before)

    def test_legacy_upgrade_keeps_unmanaged_revision_menu(self):
        name = 'lua/mixed_revise_menu.lua'
        (self.user / tool.CUSTOM).write_text(tool.add_block('', tool.LINES), encoding='utf-8')
        (self.user / name).write_bytes(b'mine')
        before = self.files()
        with self.assertRaisesRegex(SystemExit, name):
            self.quiet(tool.install, self.user)
        self.assertEqual(self.files(), before)
        self.assertEqual(self.quiet(tool.uninstall, self.user), 0)
        self.assertEqual((self.user / name).read_bytes(), b'mine')

    def test_interrupted_install_can_be_removed_and_repeated(self):
        """The disk fills up while each text file is written; nothing partial may stay behind."""
        real = tempfile.NamedTemporaryFile
        path = self.user / tool.CUSTOM
        path.write_bytes(BUSY.encode())
        before = self.files()
        backup = tool.CUSTOM + '.before-mixed-input'
        # In order: the backup, the list of files, the dictionary, the patch, the list again.
        for stop in range(1, 6):
            with self.subTest(stop=stop):
                calls = 0

                def full(*args, **kwargs):
                    nonlocal calls
                    calls += 1
                    tmp = real(*args, **kwargs)
                    if calls == stop:
                        write = tmp.write

                        def partial(data):
                            write(data[:10])
                            raise OSError(errno.ENOSPC, 'disk full')
                        tmp.write = partial
                    return tmp

                with mock.patch.object(tool.tempfile, 'NamedTemporaryFile', full), self.assertRaises(OSError):
                    self.quiet(tool.install, self.user, self.terms)
                self.assertEqual(calls, stop)
                self.assertIn(self.files().get(backup), (None, BUSY.encode()))
                self.assertEqual(self.quiet(tool.uninstall, self.user), 0)
                after = self.files()
                after.pop(backup, None)
                self.assertEqual(after, before)
                (self.user / backup).unlink(missing_ok=True)
        self.quiet(tool.install, self.user, self.terms)
        self.assertIn('云翎\tyún líng', self.files()['mixed_terms.dict.yaml'].decode())

    @unittest.skipUnless(os.name == 'posix', 'file modes')
    def test_the_patch_keeps_its_permissions(self):
        path = self.user / tool.CUSTOM
        path.write_bytes(BUSY.encode())
        path.chmod(0o640)
        self.quiet(tool.install, self.user)
        self.assertEqual(path.stat().st_mode & 0o777, 0o640)
        self.quiet(tool.uninstall, self.user)
        self.assertEqual(path.stat().st_mode & 0o777, 0o640)

    def test_shortcuts_are_off_unless_the_user_binds_keys(self):
        self.assertIn(f'  {tool.KEYS}: [{{when: has_menu, accept: Control+a, toggle: xxxxx}}',
                      tool.add_block('', tool.LINES))
        own = 'patch:\n  key_binder/bindings/+:\n    - {when: has_menu, accept: Control+a, toggle: tone_hint}\n'
        text = tool.add_block(own, tool.LINES)
        self.assertEqual(text.count(tool.KEYS), 1)
        self.assertTrue(text.startswith(own))

    def test_later_edits_survive_uninstall(self):
        (self.user / tool.CUSTOM).write_bytes(BUSY.encode())
        self.quiet(tool.install, self.user)
        path = self.user / tool.CUSTOM
        path.write_bytes(path.read_bytes() + b'  menu/page_size: 9\n')
        self.quiet(tool.uninstall, self.user)
        self.assertEqual(path.read_bytes().decode(), BUSY + '  menu/page_size: 9\n')


class SquirrelTest(unittest.TestCase):
    """The macOS checks, without Squirrel and without writing any extended attribute."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.lib = Path(tmp.name) / 'librime_mixed_input.dylib'

    def test_library_must_export_the_module_and_link_squirrel_lua(self):
        self.lib.write_bytes(b'\0_luaopen_rime_mixed_split\0@rpath/librime-lua.dylib\0')
        self.assertIsNone(tool.squirrel_library_error(self.lib))
        self.lib.write_bytes(b'\0_luaopen_rime_mixed_split\0')
        self.assertIn("Squirrel's Lua", tool.squirrel_library_error(self.lib))
        self.lib.write_bytes(b'@rpath/librime-lua.dylib')
        self.assertIn('luaopen_rime_mixed_split', tool.squirrel_library_error(self.lib))
        self.assertIsNotNone(tool.squirrel_library_error(self.lib.with_name('missing.dylib')))

    def test_only_a_present_download_flag_is_cleared(self):
        listed = mock.Mock(stdout='com.apple.provenance\ncom.apple.quarantine\n')
        with mock.patch.object(tool.subprocess, 'run', side_effect=[listed, mock.Mock()]) as run, \
                contextlib.redirect_stdout(io.StringIO()):
            tool.unquarantine(self.lib)
        self.assertEqual(run.call_args_list[1].args[0], ['xattr', '-d', 'com.apple.quarantine', str(self.lib)])
        with mock.patch.object(tool.subprocess, 'run', return_value=mock.Mock(stdout='com.apple.provenance\n')) as run:
            tool.unquarantine(self.lib)
        self.assertEqual(run.call_count, 1)


if __name__ == '__main__':
    unittest.main()
