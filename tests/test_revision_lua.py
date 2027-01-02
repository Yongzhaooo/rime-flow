"""Runs tests/test_revision_lua.lua with a plain Lua 5.4 interpreter when one is installed."""
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LUA = next((shutil.which(n) for n in ('lua5.4', 'lua54', 'lua') if shutil.which(n)), None)


@unittest.skipUnless(LUA, 'no Lua 5.4 interpreter')
class RevisionLuaTest(unittest.TestCase):
    def test_recent_choice_storage(self):
        subprocess.run([LUA, 'tests/test_r4_recent.lua'], cwd=ROOT, check=True)

    def test_sentence_rank_reads_every_candidate_once(self):
        subprocess.run([LUA, 'tests/test_mixed_rank.lua'], cwd=ROOT, check=True)

    def test_plaintext_learning_requires_each_legacy_opt_in(self):
        for mode in ('default', 'off', 'remember', 'recent_file'):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp) / 'mixed-input'
                root.mkdir()
                (root / 'english.tsv').touch()
                learned, recent = root / 'learned.tsv', root / 'recent.tsv'
                if mode == 'off':
                    learned.write_bytes(b'oldword\t1\n')
                    recent.write_bytes(b'# mixed_recent v1\n')
                before = {p: p.read_bytes() for p in root.iterdir()}
                result = subprocess.run([LUA, 'tests/test_learning_privacy.lua', tmp, mode], cwd=ROOT,
                                        capture_output=True, check=True)
                # Positive controls: each explicit legacy setting exposes only its own record.
                if mode == 'remember':
                    self.assertEqual(learned.read_bytes().splitlines(), [b'qivora\t1'])
                    before[learned] = learned.read_bytes()
                if mode == 'recent_file':
                    self.assertIn('\tyunling\t云翎\t', recent.read_text(encoding='utf-8'))
                    before[recent] = recent.read_bytes()
                self.assertEqual({p: p.read_bytes() for p in Path(tmp).rglob('*') if p.is_file()}, before)
                for marker in (b'qivora', '云翎'.encode()):
                    self.assertNotIn(marker, (result.stdout + result.stderr).lower())

    def test_pure_helpers(self):
        res = subprocess.run([LUA, 'tests/test_revision_lua.lua', 'lua/mixed_split.lua'],
                             cwd=ROOT, capture_output=True, text=True, encoding='utf-8')
        self.assertEqual(res.returncode, 0, res.stderr)


if __name__ == '__main__':
    unittest.main()
