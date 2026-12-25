#!/usr/bin/env bash
# Add the plugin to a Squirrel user directory, or take it out again, then restart Squirrel.
#
#   macos/install.sh install   [Rime user directory] [--terms terms.tsv]
#   macos/install.sh uninstall [Rime user directory]
#
# The directory defaults to ~/Library/Rime, Squirrel's own. Back it up first. Build the
# library with macos/build.sh and the word lists with tools/bootstrap.py beforehand.
# SQUIRREL_APP points at another Squirrel.app; SQUIRREL_RELOAD=0 skips the restart.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

action=${1:-}
if [[ $action != install && $action != uninstall ]]; then
  sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
fi
shift
user=$HOME/Library/Rime
if [[ $# -gt 0 && $1 != --* ]]; then
  user=$1
  shift
fi
app=${SQUIRREL_APP:-/Library/Input Methods/Squirrel.app}
if [[ ! -x $app/Contents/MacOS/Squirrel ]]; then
  echo "Squirrel is not installed at $app" >&2
  exit 1
fi
if [[ ! -d $user ]]; then
  echo "No Rime user directory at $user; switch to Squirrel once so that it creates one." >&2
  exit 1
fi

# Sentence ranking needs librime 1.17 or later; the rest works on older engines.
rime=$(otool -L "$app/Contents/Frameworks/librime.1.dylib" |
  sed -n 's/.*librime\.1\.dylib.*current version \([0-9.]*\)).*/\1/p' | head -n 1)
if [[ -n $rime ]] && [[ $(printf '%s\n1.17.0\n' "$rime" | sort -V | head -n 1) != 1.17.0 ]]; then
  echo "Squirrel's librime is $rime: mixed input works, sentence ranking needs 1.17 or later."
fi

if command -v uv > /dev/null; then
  uv run -q --no-project --with pypinyin==0.55.0 python -B tools/install.py "$action" "$user" "$@"
else
  python3 -B tools/install.py "$action" "$user" "$@"
fi

if [[ ${SQUIRREL_RELOAD:-1} == 1 ]]; then
  # librime-lua keeps one Lua state per process and `require` caches modules, so a redeploy
  # would leave the old Lua files running. macOS starts the input method again at once.
  "$app/Contents/MacOS/Squirrel" --quit
  echo 'Restarted Squirrel; it redeploys on start.'
fi
