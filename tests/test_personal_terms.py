import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from tools import recent_choices
from tools.profile_terms import (CHOICES, JOURNAL, MARK, PACK, TERMS, Profile, Refused, init, parse, plan_add,
                                 plan_restore, plan_undo, review, show)


class ProfileTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.root = self.dir / 'user'
        (self.root / 'build').mkdir(parents=True)
        (self.root / 'build/wanxiang.schema.yaml').write_text('x')
        init(self.root)
        self.profile = Profile(self.root)

    def file(self, name, text):
        path = self.dir / name
        path.write_text(text, encoding='utf-8', newline='\n')
        return path

    def sources(self):
        return [
            ('ih', self.file('history.csv', 'word,timestamp_raw,input_count\n云翎,20,2\n云翎,10,4\n云铃,30,1\nherdr,5,3\n')),
            ('dict', self.file('words.yaml', '---\nname: d\n...\n云翎\tyún líng\t4\nReact\treact\t3\nGPU\tgpu\t9\n沐桥\tmù qiáo\t2\n')),
            ('userdb', self.file('db.txt', '#@/db_type\tuserdb\nmu qiao \t沐桥\tc=-2 d=0\nherdr \therdr\tc=0 d=0\n')),
            ('notes', self.file('n.md', '`react` `react` `Herdr` `Herdr` `k8s` `k8s` `Qivora` `Qivora` `Once`\n')),
        ]

    def write(self, plan):
        changes, entry = plan[:2]
        self.profile.save(changes, entry, self.profile.version())
        return entry['id']

    def test_review_explains_every_record(self):
        weight, log = review(self.sources())
        self.assertEqual(weight, {('云翎', 'yunling'): 4, ('云铃', 'yunling'): 1, ('React', 'react'): 3,
                                  ('GPU', 'gpu'): 9, ('Qivora', 'qivora'): 2})
        why = {(r['word'], r['source'].split(':')[0]): (r['result'], r['reason']) for r in log}
        self.assertEqual(why['云翎', 'dict'][0], 'duplicate')
        self.assertIn('deleted in', why['沐桥', 'dict'][1])
        self.assertIn('deleted in', why['Herdr', 'notes'][1])  # deletion ignores case
        self.assertIn('conflicts with the more frequent spelling React', why['react', 'notes'][1])
        self.assertIn('digits', why['k8s', 'notes'][1])
        self.assertEqual(why['Once', 'notes'][1], 'seen only once')
        self.assertIn('only supplies Chinese', why['herdr', 'ih'][1])

    def test_undo_and_restore_return_every_byte(self):
        self.write(plan_add(self.profile, self.sources()))
        (self.root / CHOICES).write_bytes(b'gpu\t1\nreact\t2\ncheck\t-1\n')
        other = self.root / 'unrelated.txt'
        other.write_bytes(b'keep\r\n')
        before = {n: (self.root / n).read_bytes() for n in (TERMS, CHOICES, PACK)}
        undo = self.write(plan_undo(self.profile, 'REACT', 'both'))
        self.assertEqual(show(self.profile, 'React'), {'word': 'React', 'term rows': [], 'choices': 0,
                                                       'effect': 'none', 'undone': [undo]})
        self.assertEqual((self.root / CHOICES).read_bytes(), b'gpu\t1\ncheck\t-1\n')
        self.write(plan_restore(self.profile, undo))
        self.assertEqual({n: (self.root / n).read_bytes() for n in before}, before)
        with self.assertRaises(Refused):
            plan_restore(self.profile, undo)
        undo = self.write(plan_undo(self.profile, '云翎', 'term'))
        self.assertNotIn('云翎', self.profile.text(PACK))
        self.write(plan_restore(self.profile, undo))
        self.assertEqual({n: (self.root / n).read_bytes() for n in before}, before)
        self.assertEqual(other.read_bytes(), b'keep\r\n')

    def test_restore_keeps_later_choices_and_refuses_to_overwrite(self):
        (self.root / CHOICES).write_bytes(b'gpu\t3\n')
        undo = self.write(plan_undo(self.profile, 'gpu', 'choices'))
        (self.root / CHOICES).write_bytes(b'gpu\t-1\nnew\t1\n')
        with self.assertRaises(Refused):
            plan_restore(self.profile, undo)
        (self.root / CHOICES).write_bytes(b'new\t1\n')
        self.write(plan_restore(self.profile, undo))
        self.assertEqual((self.root / CHOICES).read_bytes(), b'gpu\t3\nnew\t1\n')

    def test_refuses_stale_foreign_running_and_broken(self):
        (self.root / CHOICES).write_bytes(b'gpu\t3\n')
        changes, entry = plan_undo(self.profile, 'gpu', 'both')
        seen = self.profile.version()
        (self.root / CHOICES).write_bytes(b'gpu\t2\n')
        with self.assertRaises(Refused):
            self.profile.save(changes, entry, seen)
        (self.root / 'stats.userdb').mkdir()
        (self.root / 'stats.userdb/LOCK').mkdir()  # cannot be opened, like a file held by an engine
        with self.assertRaises(Refused):
            self.profile.save(changes, entry, self.profile.version())
        self.assertFalse((self.root / JOURNAL).exists())
        self.assertEqual((self.root / CHOICES).read_bytes(), b'gpu\t2\n')
        for bad in ('UI\tui\t2\n', 'k8s\tk8s\t2\n', 'herdr\therdr\t2\n\n', 'a\tabc\t0\n'):
            with self.assertRaises(Refused):
                parse(bad)
        with self.assertRaises(Refused):
            Profile(self.dir)
        with self.assertRaises(Refused):  # a used directory, such as the everyday one
            (self.root / MARK).unlink()
            init(self.root)

    @unittest.skipIf(os.name == 'nt', 'Windows refuses to open the LOCK file instead')
    def test_refuses_while_another_process_holds_the_database(self):
        (self.root / CHOICES).write_bytes(b'gpu\t3\n')
        recent = self.root / recent_choices.FILE
        recent.write_text(recent_choices.HEADER + '\n' + ''.join(
            f'{i}-0-0\t{i}\tta\t她\t+\t.\n' for i in range(9)), encoding='utf-8')
        before = recent.read_bytes()
        lock = self.root / 'stats.userdb/LOCK'
        lock.parent.mkdir()
        lock.touch()
        # The lock LevelDB takes on Linux and macOS: opening the file still succeeds.
        engine = subprocess.Popen(
            [sys.executable, '-c', 'import fcntl, sys; f = open(sys.argv[1], "r+b"); '
             'fcntl.lockf(f, fcntl.LOCK_EX); print("held", flush=True); sys.stdin.read()', str(lock)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(engine.stdout.readline(), 'held\n')
            with self.assertRaises(Refused):
                self.write(plan_undo(self.profile, 'gpu', 'choices'))
            for command in (['compact', str(self.root)], ['forget', str(self.root), 'ta']):
                with self.assertRaises(SystemExit):
                    recent_choices.main(command)
            self.assertEqual((self.root / CHOICES).read_bytes(), b'gpu\t3\n')
            self.assertEqual(recent.read_bytes(), before)
        finally:
            engine.communicate()
        self.write(plan_undo(self.profile, 'gpu', 'choices'))
        recent_choices.main(['compact', str(self.root)])
        self.assertLess(len(recent.read_bytes()), len(before))


if __name__ == '__main__':
    unittest.main()
