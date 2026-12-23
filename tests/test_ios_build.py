import json
import plistlib
import re
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'ios'))
import build  # noqa: E402

ID = 'io.github.yongzhaooo.rimeflow'


class LockTest(unittest.TestCase):
    def test_every_platform_gets_the_same_libraries(self):
        (repository, commit), prebuilt = build.read_lock((ROOT / 'ios/source.lock').read_text())
        self.assertTrue(repository.startswith('https://github.com/'))
        self.assertRegex(commit, r'^[0-9a-f]{40}$')
        for files in prebuilt.values():
            for sha in files.values():
                self.assertRegex(sha, r'^[0-9a-f]{64}$')
        device = build.wanted(prebuilt, 'OS64')
        simulator = build.wanted(prebuilt, 'SIMULATORARM64')
        self.assertEqual({n.replace('.tar', '-arm64.tar') for n in device}, set(simulator))
        self.assertIn('librime.tar.bz2', device)

    def test_a_line_that_cannot_be_read_stops_the_build(self):
        source = 'source https://example.org/a.git abc\n'
        for bad in ('prebuilt ios a.tar.bz2\n', 'other x y\n', source,
                    'prebuilt ios a 1\nprebuilt ios a 2\n'):
            with self.subTest(bad), self.assertRaises(SystemExit):
                build.read_lock(source + bad)
        with self.assertRaises(SystemExit):
            build.read_lock('# nothing\n')


class PatchTest(unittest.TestCase):
    def test_identifiers_agree(self):
        """The app and the keyboard only find each other when the group is the same everywhere."""
        added = [line[1:] for line in (ROOT / 'ios/flow.patch').read_text().splitlines()
                 if line.startswith('+') and not line.startswith('+++')]
        groups = {g for line in added for g in re.findall(r'group\.[\w.]+', line)}
        self.assertEqual(groups, {f'group.{ID}'})
        self.assertIn(f'set(BUNDLE_IDENTIFIER "{ID}")', added)

    def test_the_static_plugin_answers_every_name_the_scripts_ask_for(self):
        asked = set()
        for name in build.LUA_FILES:
            text = (ROOT / f'lua/mixed_{name}.lua').read_text(encoding='utf-8')
            asked |= set(re.findall(r'luaopen_rime_\w+', text))
        linit = (ROOT / 'ios/native/linit.c').read_text()
        self.assertTrue(asked)
        for name in asked:
            self.assertIn(f'{{"{name}", {name}}}', linit)


class DataTest(unittest.TestCase):
    def test_our_files_replace_those_of_wanxiang(self):
        with tempfile.TemporaryDirectory() as tmp:
            wanxiang, lists, target = (Path(tmp) / name for name in ('wanxiang', 'lists', 'out'))
            (wanxiang / 'lua').mkdir(parents=True)
            lists.mkdir()
            for name in ('wanxiang.schema.yaml', 'wanxiang_t9.schema.yaml', 'custom_phrase.txt',
                         'default.custom.yaml'):
                (wanxiang / name).write_text('theirs')
            for name in build.LISTS:
                (lists / name).write_text(name)
            (target / 'old').mkdir(parents=True)
            build.assemble(wanxiang, lists, target)
            names = {str(p.relative_to(target)) for p in target.rglob('*') if p.is_file()}
            self.assertEqual(names, {
                'wanxiang.schema.yaml', 'default.custom.yaml', 'wanxiang.custom.yaml',
                'custom_phrase.dict.yaml', 'mixed_birds.dict.yaml', 'mixed-input/segment.params',
                *(f'mixed-input/{name}' for name in build.LISTS),
                *(f'lua/mixed_{name}.lua' for name in build.LUA_FILES)})
            self.assertNotEqual((target / 'default.custom.yaml').read_text(encoding='utf-8'), 'theirs')


class AppTest(unittest.TestCase):
    def bundle(self, tmp):
        app = Path(tmp) / 'Fcitx5.app'
        files = {
            'Fcitx5': b'app', 'PlugIns/Rime.appex/Rime': b'keyboard',
            'Frameworks/FcitxRuntime.framework/FcitxRuntime': b'..only the built-in plugin can be loaded..',
            'Info.plist': plistlib.dumps({'CFBundleIdentifier': ID}),
            'PlugIns/Rime.appex/Info.plist': plistlib.dumps({'CFBundleIdentifier': f'{ID}.Rime'}),
        }
        for name in ('build/default.yaml', 'build/wanxiang.schema.yaml', 'build/wanxiang.table.bin',
                     'build/wanxiang.prism.bin', 'lua/mixed_split.lua', 'mixed-input/segment.bin',
                     'mixed-input/sentence.model'):
            files[f'PlugIns/Rime.appex/share/rime-data/{name}'] = b'data'
        for name, content in files.items():
            (app / name).parent.mkdir(parents=True, exist_ok=True)
            (app / name).write_bytes(content)
        (app / 'Fcitx5').chmod(0o755)
        return app

    def test_a_complete_app_passes(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(build, 'output', return_value='U _open'):
            self.assertEqual(build.check_bundle(self.bundle(tmp)), [])

    def test_problems_are_named(self):
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(build, 'output', return_value='U _dlopen'):
            app = self.bundle(tmp)
            (app / 'PlugIns/Rime.appex/share/rime-data/mixed-input/segment.bin').unlink()
            (app / 'Frameworks/FcitxRuntime.framework/FcitxRuntime').write_bytes(b'')
            (app / 'PlugIns/Mozc.appex').mkdir()
            (app / 'Info.plist').write_bytes(plistlib.dumps({'CFBundleIdentifier': 'org.fcitx.Fcitx5'}))
            text = '\n'.join(build.check_bundle(app))
        for part in ('segment.bin', 'not linked', 'Mozc.appex', 'org.fcitx.Fcitx5', 'calls dlopen'):
            self.assertIn(part, text)

    def test_ipa_layout(self):
        with tempfile.TemporaryDirectory() as tmp:
            ipa = Path(tmp) / 'a.ipa'
            build.pack_ipa(self.bundle(tmp), ipa)
            with zipfile.ZipFile(ipa) as archive:
                self.assertTrue(all(n.startswith('Payload/Fcitx5.app/') for n in archive.namelist()))
                mode = archive.getinfo('Payload/Fcitx5.app/Fcitx5').external_attr >> 16
            self.assertEqual(mode & 0o777, 0o755)
            self.assertEqual([p.name for p in Path(tmp).glob('*.part')], [])

    def test_newest_iphone(self):
        prefix = 'com.apple.CoreSimulator.SimRuntime.'
        listing = {'devices': {
            f'{prefix}iOS-9-3': [{'name': 'iPhone 6', 'udid': 'old'}],
            f'{prefix}iOS-27-1': [{'name': 'iPad Air', 'udid': 'pad'}, {'name': 'iPhone 17', 'udid': 'new'}],
            f'{prefix}iOS-iPhone19-27-2': [{'name': 'iPhone Duo', 'udid': 'own runtime'}],
            f'{prefix}watchOS-27-0': [{'name': 'Watch', 'udid': 'watch'}]}}
        self.assertEqual(build.newest_iphone(json.dumps(listing)), 'new')
        with self.assertRaises(SystemExit):
            build.newest_iphone('{"devices": {}}')

    def test_versions_apple_accepts(self):
        for tag, expected in (('v0.2.0', '0.2.0'), ('v1.0', '1.0.0'), ('v0.3.0-rc1', '0.3.0'),
                              ('', '0.0.0'), ('v1.x', '0.0.0')):
            self.assertEqual(build.plain_version(tag), expected)


if __name__ == '__main__':
    unittest.main()
