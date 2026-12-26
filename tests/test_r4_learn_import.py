import contextlib
import io
import re
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools import import_terms as it
from tools import profile_terms as pt
from tools.profile_terms import JOURNAL, TERMS, Profile, Refused, init


class ImportTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.root = self.dir / 'user'
        (self.root / 'build').mkdir(parents=True)
        (self.root / 'build/wanxiang.schema.yaml').write_text('x')
        init(self.root)
        self.profile = Profile(self.root)

    def file(self, name, text, encoding='utf-8'):
        path = self.dir / name
        path.write_bytes(text.encode(encoding))
        return path

    def cli(self, *argv):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            try:
                it.main([str(a) for a in argv])
            except SystemExit as e:
                return out.getvalue() + str(e.code)
        return out.getvalue()

    def run_twice(self, *argv):
        """Preview, then write with the printed token, as a person would."""
        out = self.cli(*argv)
        token = re.search(r'--write (\w+)', out)
        return self.cli(*argv, '--write', token.group(1)) if token else out

    def add(self, kind, path):
        return self.run_twice('add', self.root, f'--{kind}', path)

    def terms(self):
        return (self.root / TERMS).read_text(encoding='utf-8') if (self.root / TERMS).exists() else ''

    def sid(self, name):
        return next(s for s, v in it.state(self.profile)[0].items() if name in v['names'])

    def test_every_format_previews_without_writing(self):
        srcs = {'ih': self.file('h.csv', 'word,timestamp_raw,input_count\n云翎,20,2\n'),
                'userdb': self.file('db.txt', '#@/db_type\tuserdb\nqivora \tQivora\tc=3 d=0\n'),
                'notes': self.file('n.md', '`herdr` and `herdr`\n'),
                'terms': self.file('t.tsv', 'reqs\treqs\t2\n')}
        for kind, path in srcs.items():
            out = self.cli('preview', self.root, f'--{kind}', path)
            self.assertIn('preview only', out, kind)
        self.assertFalse((self.root / TERMS).exists())
        self.assertFalse((self.root / JOURNAL).exists())

    def test_wrong_token_and_hand_edit_are_refused(self):
        notes = self.file('n.md', '`herdr` `herdr`\n')
        out = self.cli('add', self.root, '--notes', notes)
        token = re.search(r'--write (\w+)', out).group(1)
        self.assertIn('refused', self.cli('add', self.root, '--notes', notes, '--write', 'beef'))
        (self.root / TERMS).write_text('mine\tmine\t1\n', encoding='utf-8')
        self.assertIn('changed since the preview', self.cli('add', self.root, '--notes', notes, '--write', token))
        self.assertEqual(self.terms(), 'mine\tmine\t1\n')
        # The source changes after its preview.
        token = re.search(r'--write (\w+)', self.cli('add', self.root, '--notes', notes)).group(1)
        notes.write_text('`herdr` `herdr` `Qivora` `Qivora`\n', encoding='utf-8')
        self.assertIn('changed since the preview', self.cli('add', self.root, '--notes', notes, '--write', token))
        self.assertEqual(self.terms(), 'mine\tmine\t1\n')

    def test_second_import_and_revoke_keep_what_another_source_supports(self):
        a = self.file('a.md', '`herdr` `herdr` `Qivora` `Qivora`\n')
        b = self.file('b.tsv', 'herdr\therdr\t3\nzellij\tzellij\t2\n')
        self.add('notes', a)
        self.assertIn('imported already', self.add('notes', a))
        self.add('terms', b)
        self.assertEqual(self.terms(), 'Qivora\tqivora\t2\nherdr\therdr\t2\nzellij\tzellij\t2\n')
        self.run_twice('revoke', self.root, self.sid('a.md'))
        self.assertEqual(self.terms(), 'herdr\therdr\t2\nzellij\tzellij\t2\n')
        # herdr was added by the first import; with both revoked nothing of theirs is left.
        self.run_twice('revoke', self.root, self.sid('b.tsv'))
        self.assertEqual(self.terms(), '')
        self.run_twice('reactivate', self.root, self.sid('a.md'))
        self.assertEqual(self.terms(), 'Qivora\tqivora\t2\nherdr\therdr\t2\n')

    def test_hand_written_rows_survive_revoke(self):
        (self.root / TERMS).write_text('herdr\therdr\t9\n', encoding='utf-8')
        a = self.file('a.md', '`herdr` `herdr` `Qivora` `Qivora`\n')
        self.add('notes', a)
        self.run_twice('revoke', self.root, self.sid('a.md'))
        self.assertEqual(self.terms(), 'herdr\therdr\t9\n')

    def test_rejected_word_does_not_come_back(self):
        self.add('notes', self.file('a.md', '`herdr` `herdr` `Qivora` `Qivora`\n'))
        self.run_twice('reject', self.root, 'HERDR')
        self.add('terms', self.file('b.tsv', 'herdr\therdr\t3\n'))
        self.assertNotIn('herdr', self.terms())
        self.run_twice('unreject', self.root, 'herdr')
        self.assertIn('herdr\therdr', self.terms())

    def test_documents_count_once_however_often_copied(self):
        para = 'Run `kubeadm` first.\n\nThen `kubeadm` again.\n'
        one = self.file('one.md', para * 3)
        copy = self.file('copy.md', para * 3)
        weight, log = it.supported('docs', [one, copy])
        self.assertEqual(weight, {})
        self.assertIn('one document', log[0]['reason'])
        other = self.file('other.md', 'Use `kubeadm` to join.\n')
        weight, _ = it.supported('docs', [one, copy, other])
        self.assertEqual(weight, {('kubeadm', 'kubeadm'): 2})

    def test_bad_encoding_and_too_many_rows_write_nothing(self):
        bad = self.file('bad.tsv', '云翎\tyun ling\t2\n', encoding='gbk')
        self.assertIn('refused', self.cli('preview', self.root, '--terms', bad))
        rows = ''.join(f'w{chr(97 + i // 26 // 26 % 26)}{chr(97 + i // 26 % 26)}{chr(97 + i % 26)}x\tw{chr(97 + i // 26 // 26 % 26)}{chr(97 + i // 26 % 26)}{chr(97 + i % 26)}x\t1\n' for i in range(2001))
        out = self.add('terms', self.file('big.tsv', rows))
        self.assertIn('limit is 2000', out)
        self.assertFalse((self.root / TERMS).exists())

    def test_reading_given_by_the_source_is_kept(self):
        self.add('terms', self.file('r.tsv', '重载\tchong zai\t3\n'))
        self.add('ih', self.file('h.csv', 'word,timestamp_raw,input_count\n重载,20,2\n'))
        self.assertEqual(self.terms(), '重载\tchongzai\t3\n')

    def test_case_variants_keep_one_spelling(self):
        weight, _ = it.supported('terms', [self.file('c.tsv', 'reqs\treqs\t2\nReqs\treqs\t5\n')])
        self.assertEqual(weight, {('Reqs', 'reqs'): 5})

    def test_refused_write_does_not_block_later_commands(self):
        notes = self.file('a.md', '`herdr` `herdr`\n')
        with mock.patch.object(Profile, 'running', return_value=['x.userdb']):
            self.assertIn('an engine still uses this profile', self.add('notes', notes))
        self.assertFalse((self.root / it.PENDING).exists())
        # Nothing was written, so editing the list by hand is not a conflict.
        (self.root / TERMS).write_text('mine\tmine\t1\n', encoding='utf-8')
        self.assertIn('written as 1', self.add('notes', notes))
        self.assertEqual(self.terms(), 'mine\tmine\t1\nherdr\therdr\t2\n')

    def interrupt(self, name):
        """Import a term, but fail when `name` is about to be written."""
        real = pt.write

        def write(path, text):
            # Resolve both paths so /var -> /private/var symlinks on macOS still match.
            if Path(path).resolve() == (self.root / name).resolve():
                raise OSError('disk full')
            real(path, text)

        with mock.patch.object(pt, 'write', write):
            self.assertIn('disk full', self.add('notes', self.file('a.md', '`herdr` `herdr`\n')))
        self.assertTrue((self.root / it.PENDING).exists())

    def test_write_cut_short_before_the_terms_is_dropped(self):
        self.interrupt(TERMS)
        self.assertIn('not written; dropped', self.cli('sources', self.root))
        self.assertEqual((self.terms(), self.profile.journal()), ('', []))
        self.assertFalse((self.root / it.PENDING).exists())

    def test_write_cut_short_before_the_journal_is_finished(self):
        self.interrupt(JOURNAL)
        # The engine must be stopped for the rest of the write too.
        with mock.patch.object(Profile, 'running', return_value=['x.userdb']):
            self.assertIn('an engine still uses this profile', self.cli('sources', self.root))
        self.assertIn('was finished', self.cli('sources', self.root))
        self.assertEqual(self.terms(), 'herdr\therdr\t2\n')
        self.assertEqual([e['op'] for e in self.profile.journal()], ['import'])
        self.assertFalse((self.root / it.PENDING).exists())

    def test_hand_edit_after_a_write_cut_short_is_left_alone(self):
        self.interrupt(JOURNAL)
        (self.root / TERMS).write_text('mine\tmine\t1\n', encoding='utf-8')
        self.assertIn('compare it with', self.cli('sources', self.root))
        self.assertEqual(self.terms(), 'mine\tmine\t1\n')
        self.assertTrue((self.root / it.PENDING).exists())


if __name__ == '__main__':
    unittest.main()
