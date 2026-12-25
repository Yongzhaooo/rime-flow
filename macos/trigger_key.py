"""Says which physical key starts speech: Rime's Alt_R is whatever the system calls right Option.

    python3 macos/trigger_key.py

Reads the modifier remapping of System Settings > Keyboard > Modifier Keys from
`defaults -currentHost export -g -`; prints nothing when right Option is still right Option.
"""
import plistlib
import subprocess
import sys

RIGHT_OPTION = 0x7000000E6
NAMES = {
    0x700000039: 'Caps Lock', 0x7000000E0: '左 Control', 0x7000000E1: '左 Shift',
    0x7000000E2: '左 Option', 0x7000000E3: '左 Command', 0x7000000E4: '右 Control',
    0x7000000E5: '右 Shift', 0x7000000E6: '右 Option', 0x7000000E7: '右 Command',
    0xFF00000003: 'Fn', 0xFF0100000003: 'Fn',
}


def notice(prefs):
    """One line per keyboard whose right Option no longer comes from the right Option key."""
    found = []
    for name, mapping in sorted(prefs.items()):
        if not name.startswith('com.apple.keyboard.modifiermapping.') or not isinstance(mapping, list):
            continue
        pairs = {m.get('HIDKeyboardModifierMappingSrc'): m.get('HIDKeyboardModifierMappingDst')
                 for m in mapping if isinstance(m, dict)}
        if pairs.get(RIGHT_OPTION, RIGHT_OPTION) != RIGHT_OPTION:
            keys = [NAMES.get(src, hex(src)) for src, dst in pairs.items() if dst == RIGHT_OPTION]
            found.append((name.rsplit('.', 1)[-1], keys))
    lines = []
    for board, keys in found:
        # The vendor-product id only helps to tell several keyboards apart.
        which = f'键盘 {board} ' if len(found) > 1 else ''
        if keys:
            lines.append(f'{which}修饰键改过：请按住物理{"或".join(keys)} 说话，系统把它当作右 Option。')
        else:
            lines.append(f'{which}右 Option 被改成了别的键，没有键能触发语音；'
                         '可在系统设置 → 键盘 → 键盘快捷键 → 修饰键里改回。')
    return lines


def main():
    try:
        raw = subprocess.run(['defaults', '-currentHost', 'export', '-g', '-'], check=True,
                             capture_output=True).stdout
        prefs = plistlib.loads(raw)
    except (OSError, subprocess.CalledProcessError, plistlib.InvalidFileException):
        return
    for line in notice(prefs):
        print(line)


if __name__ == '__main__':
    sys.exit(main())
