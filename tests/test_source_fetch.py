"""Both phone builds fetch a pinned upstream tree; a download that stopped must not block the next."""
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'ios'))
import build  # noqa: E402

FILES = ('app.txt', 'lib/a', 'plugin/rime/src/main/cpp/fcitx5-rime/a')


@unittest.skipIf(sys.platform == 'win32', 'the phone apps are not built on Windows')
class SourceFetchTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name).resolve()
        self.src = self.tmp / 'src'
        self.upstream = self.tmp / 'upstream'
        for name in FILES:
            (self.upstream / name).parent.mkdir(parents=True, exist_ok=True)
            (self.upstream / name).write_text('old\n')
        self.git(self.upstream, 'init', '-q')
        self.git(self.upstream, 'add', '.')
        self.git(self.upstream, '-c', 'user.name=t', '-c', 'user.email=t@example.org',
                 '-c', 'commit.gpgsign=false', 'commit', '-q', '-m', 'upstream')
        self.commit = self.git(self.upstream, 'rev-parse', 'HEAD').strip()
        (self.upstream / 'app.txt').write_text('new\n')
        self.patch = self.tmp / 'flow.patch'
        self.patch.write_text(self.git(self.upstream, 'diff', '--binary', '--full-index'))

    def git(self, where, *command):
        return subprocess.run(['git', '-C', str(where), *command], check=True,
                              capture_output=True, text=True).stdout

    def ios(self, commit=None):
        with mock.patch.multiple(build, SRC=self.src, PATCH=self.patch, SUBMODULES={}):
            build.prepare((str(self.upstream), commit or self.commit))

    def android(self, commit=None):
        here = self.tmp / 'android/fcitx5'
        here.mkdir(parents=True, exist_ok=True)
        shutil.copy(ROOT / 'android/fcitx5/build.sh', here)
        # This script compares with abbreviated object names, the iOS one with full ones.
        (here / 'flow.patch').write_text(self.git(self.upstream, 'diff', '--binary'))
        (here / 'source.lock').write_text(
            f"UPSTREAM_REPOSITORY='{self.upstream}'\nUPSTREAM_COMMIT={commit or self.commit}\n")
        subprocess.run(['bash', here / 'build.sh', '--prepare'], check=True, capture_output=True,
                       env={**os.environ, 'RIME_FLOW_SOURCE_DIR': str(self.src)})

    def each(self):
        for prepare in (self.ios, self.android):
            with self.subTest(prepare.__name__):
                shutil.rmtree(self.src, ignore_errors=True)
                yield prepare

    def assert_ready(self):
        self.assertEqual(self.git(self.src, 'rev-parse', 'HEAD').strip(), self.commit)
        self.assertEqual({(self.src / name).read_text() for name in FILES[1:]}, {'old\n'})
        self.assertEqual((self.src / 'app.txt').read_text(), 'new\n')

    def test_a_failed_fetch_can_be_repeated(self):
        for prepare in self.each():
            with self.assertRaises(subprocess.CalledProcessError):
                prepare('0' * 40)
            prepare()
            self.assert_ready()
            prepare()
            self.assert_ready()

    def test_files_of_a_stopped_checkout_are_replaced(self):
        for prepare in self.each():
            self.git(self.tmp, 'init', '-q', str(self.src))
            (self.src / 'app.txt').write_text('ol')
            prepare()
            self.assert_ready()

    def test_a_directory_that_is_not_a_checkout_is_left_alone(self):
        for prepare in self.each():
            self.src.mkdir()
            (self.src / 'app.txt').write_text('mine\n')
            with self.assertRaises((SystemExit, subprocess.CalledProcessError)):
                prepare()
            self.assertEqual([p.name for p in self.src.iterdir()], ['app.txt'])
            self.assertEqual((self.src / 'app.txt').read_text(), 'mine\n')

    def test_changes_in_a_complete_tree_are_kept(self):
        for prepare in self.each():
            prepare()
            (self.src / 'app.txt').write_text('mine\n')
            with self.assertRaises((SystemExit, subprocess.CalledProcessError)):
                prepare()
            self.assertEqual((self.src / 'app.txt').read_text(), 'mine\n')


if __name__ == '__main__':
    unittest.main()
