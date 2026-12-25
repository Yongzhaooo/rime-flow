import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

from tools.bootstrap import extract_wanxiang

FILES = ('wanxiang.schema.yaml', 'dicts/en.dict.yaml', 'lua/wanxiang/wanxiang.lua')


class ExtractTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.target = self.root / 'work/wanxiang-src'

    def archive(self, names=FILES):
        path = self.root / 'wanxiang.zip'
        with zipfile.ZipFile(path, 'w') as zf:
            for name in names:
                zf.writestr(name, name)
        return path

    def assert_complete(self):
        self.assertEqual({p.relative_to(self.target).as_posix() for p in self.target.rglob('*') if p.is_file()},
                         set(FILES))
        self.assertEqual(list(self.target.parent.iterdir()), [self.target])

    def test_interrupted_extraction_is_not_reused(self):
        archive = self.archive()

        def interrupted(zf, path):
            zf.extract(FILES[0], path)
            raise OSError('disk full')

        with mock.patch.object(zipfile.ZipFile, 'extractall', interrupted):
            with self.assertRaisesRegex(OSError, 'disk full'):
                extract_wanxiang(archive, self.target)
        self.assertEqual(extract_wanxiang(archive, self.target), self.target)
        self.assert_complete()

    def test_leftovers_are_replaced_and_a_finished_copy_is_kept(self):
        self.target.mkdir(parents=True)
        (self.target / 'stale.txt').touch()
        archive = self.archive()
        extract_wanxiang(archive, self.target)
        self.assert_complete()
        archive.unlink()
        self.assertEqual(extract_wanxiang(archive, self.target), self.target)

    def test_wrong_archive_leaves_nothing(self):
        with self.assertRaises(SystemExit):
            extract_wanxiang(self.archive(FILES[1:]), self.target)
        self.assertEqual(list(self.target.parent.iterdir()), [])


if __name__ == '__main__':
    unittest.main()
