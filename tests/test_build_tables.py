import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools import build_birds, build_english, build_pinyin

DATA = Path(__file__).resolve().parents[1] / 'data'


class TableTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / 'out.tsv'

    def file(self, name, text):
        path = self.root / name
        path.write_text(text, encoding='utf-8')
        return path

    def dictionary(self, *rows):
        return self.file('dict.yaml', '---\nname: demo\n...\n' + ''.join(f'{r}\n' for r in rows))

    def run_tool(self, tool, *args):
        argv = [tool.__name__, *map(str, args), '--out', str(self.out)]
        with mock.patch('sys.argv', argv), contextlib.redirect_stdout(io.StringIO()):
            tool.main()
        rows = [line.split('\t') for line in self.out.read_text(encoding='utf-8').splitlines()]
        self.assertEqual(rows, sorted(rows))
        return {word: int(count) for word, count in rows}


class EnglishTest(TableTest):
    def test_only_plain_words_are_kept_and_equal_rows_are_summed(self):
        source = self.dictionary('hello\thello\t3', 'hello\thello\t4', 'Hello\thello\t2', '# note\tnote\t9',
                                 "don't\tdont\t5", 'one two\tonetwo\t5', 'colour\tcolor\t5', 'short\tshort',
                                 'a' * 25 + '\t' + 'a' * 25 + '\t5')
        self.assertEqual(self.run_tool(build_english, source), {'Hello': 2, 'hello': 7})

    def test_a_listed_term_wins_the_casing_of_its_key(self):
        source = self.dictionary('docker\tdocker\t5000', 'API\tapi\t9000', 'api\tapi\t10')
        terms = self.file('terms.txt', 'docker\nDocker\napi\nkubectl\nx\nk8s\n')
        self.assertEqual(self.run_tool(build_english, source, '--terms', terms),
                         {'docker': 5000, 'Docker': 5001, 'API': 9001, 'api': 10, 'kubectl': 2000})

    def test_a_spelling_takes_the_counts_of_all_variants(self):
        source = self.dictionary('github\tgithub\t5', 'Github\tgithub\t7', 'led\tled\t9', 'ai\tai\t4')
        names = self.file('names.txt', '# GitHub\nGitHub\tgit hub\nLED\nAI\nUnknown\n')
        self.assertEqual(self.run_tool(build_english, source, '--spelling', names),
                         {'GitHub': 12, 'led': 9, 'ai': 4})

    def test_a_name_listed_twice_keeps_its_count(self):
        source = self.dictionary('github\tgithub\t5', 'Github\tgithub\t7')
        for listed in ('GitHub\nGitHub\tgit hub\n', 'Github\nGitHub\n'):
            with self.subTest(listed):
                self.out.unlink(missing_ok=True)
                names = self.file('names.txt', listed)
                self.assertEqual(self.run_tool(build_english, source, '--spelling', names), {'GitHub': 12})

    def test_an_existing_table_is_not_replaced(self):
        self.out.write_text('mine', encoding='utf-8')
        with self.assertRaises(SystemExit):
            self.run_tool(build_english, self.dictionary('hello\thello\t3'))
        self.assertEqual(self.out.read_text(encoding='utf-8'), 'mine')


class PinyinTest(TableTest):
    def test_keys_are_toneless_and_rare_phrases_are_dropped(self):
        source = self.dictionary('我\twǒ\t1', '我们\twǒ men\t20', '我门\two mén\t15', '旅途\tlǚ tú\t40',
                                 '罕见\thǎn jiàn\t29', '一二三四五\tyī èr sān sì wǔ\t99',
                                 '缺音\tquē\t99', '无数\twú shù', '卡A\tkǎ 1\t99')
        self.assertEqual(self.run_tool(build_pinyin, source), {'wo': 1, "wo'men": 35, "lv'tu": 40})

    def test_an_existing_table_is_not_replaced(self):
        self.out.write_text('mine', encoding='utf-8')
        with self.assertRaises(SystemExit):
            self.run_tool(build_pinyin, self.dictionary('我\twǒ\t1'))
        self.assertEqual(self.out.read_text(encoding='utf-8'), 'mine')


class BirdsTest(unittest.TestCase):
    def test_a_rare_character_can_be_typed_by_its_component(self):
        codes = list(build_birds.variants('鹀'))
        self.assertEqual(codes[0], 'wú')
        self.assertIn('wū', codes)
        self.assertEqual(len(codes), len(set(codes)))

    def test_the_committed_dictionary_matches_the_name_list(self):
        names = [x.strip() for x in (DATA / 'birds.txt').read_text(encoding='utf-8').splitlines()
                 if x.strip() and not x.startswith('#')]
        self.assertEqual(len(names), len(set(names)))
        self.assertTrue(build_birds.build(names) == (DATA / 'mixed_birds.dict.yaml').read_text(encoding='utf-8'),
                        'data/birds.txt changed; run tools/build_birds.py')


if __name__ == '__main__':
    unittest.main()
