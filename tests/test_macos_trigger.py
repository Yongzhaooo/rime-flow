import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'macos'))
from trigger_key import notice  # noqa: E402

KEY = 'com.apple.keyboard.modifiermapping.'
L_ALT, L_CMD, R_ALT, R_CMD = 0x7000000E2, 0x7000000E3, 0x7000000E6, 0x7000000E7


def swap(*pairs):
    return [{'HIDKeyboardModifierMappingSrc': s, 'HIDKeyboardModifierMappingDst': d} for s, d in pairs]


class TriggerKeyTest(unittest.TestCase):
    def test_untouched_or_other_keys_changed_says_nothing(self):
        self.assertEqual(notice({}), [])
        self.assertEqual(notice({KEY + '0-0-0': swap((L_CMD, L_ALT), (L_ALT, L_CMD))}), [])

    def test_swapped_option_and_command_names_right_command(self):
        lines = notice({KEY + '0-0-0': swap((L_CMD, L_ALT), (R_ALT, R_CMD), (R_CMD, R_ALT)), 'other': 1})
        self.assertEqual(lines, ['修饰键改过：请按住物理右 Command 说话，系统把它当作右 Option。'])

    def test_right_option_mapped_away_with_no_replacement_is_a_warning(self):
        lines = notice({KEY + '0-0-0': swap((R_ALT, R_CMD)), KEY + '1452-641-0': swap((R_ALT, R_CMD))})
        self.assertEqual(len(lines), 2)
        self.assertTrue(lines[0].startswith('键盘 0-0-0 右 Option 被改成了别的键'))


if __name__ == '__main__':
    unittest.main()
