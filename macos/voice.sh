#!/usr/bin/env bash
# Builds "Rime Flow Voice.app" and installs it as a LaunchAgent; see macos/README.md#语音.
#
#   macos/voice.sh build [APP]   assemble the app (default target/macos/Rime Flow Voice.app)
#   macos/voice.sh install [--keep [DIR]]
#                                build, copy to ~/Applications and start it at login; --keep
#                                saves every sentence with its audio, encrypted (default DIR
#                                ~/Library/Application Support/rime-flow/recordings)
#   macos/voice.sh uninstall     stop it and remove the app and the LaunchAgent
#
# The model comes from voice/fetch_model.sh. The first recording asks for microphone access.
# Environment: LAUNCHCTL replaces launchctl (tests), RIME_FLOW_MODEL and RIME_FLOW_RIME the
# model and Rime user directories.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
LABEL=io.github.yongzhaooo.rimeflow.voice
NAME='Rime Flow Voice.app'
LAUNCHCTL=${LAUNCHCTL:-launchctl}
INSTALLED="$HOME/Applications/$NAME"
AGENT="$HOME/Library/LaunchAgents/$LABEL.plist"
MODEL=${RIME_FLOW_MODEL:-"$HOME/Library/Application Support/rime-flow/voice-model"}
RIME=${RIME_FLOW_RIME:-"$HOME/Library/Rime"}
LOG="$HOME/Library/Logs/rime-flow-voice.log"
KEEP=

build() {
  local app=$1
  (cd "$ROOT/voice/core" && cargo build --locked --release)
  (cd "$ROOT/voice/macos" && cargo build --locked --release)
  rm -rf "$app"
  mkdir -p "$app/Contents/MacOS"
  cp "$ROOT/voice/macos/Info.plist" "$app/Contents/Info.plist"
  cp "$ROOT/voice/macos/target/release/rime-flow-voice-macos" "$ROOT/voice/core/target/release/rime-flow-voice" \
    "$app/Contents/MacOS/"
  plutil -lint -s "$app/Contents/Info.plist"
  # Ad hoc: the microphone grant is tied to this signature, so a rebuild may ask again.
  codesign --force --sign - "$app/Contents/MacOS/rime-flow-voice"
  codesign --force --sign - --identifier "$LABEL" "$app"
  codesign --verify --strict "$app"
  echo "built $app"
}

stop() {
  "$LAUNCHCTL" bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
}

install() {
  [[ -f "$MODEL/tokens.txt" ]] || { echo "no model in $MODEL; run voice/fetch_model.sh" >&2; exit 1; }
  stop
  build "$INSTALLED"
  mkdir -p "$(dirname "$AGENT")" "$(dirname "$LOG")"
  cp "$ROOT/macos/voice.plist" "$AGENT"
  plutil -replace ProgramArguments -array "$AGENT"
  local arg
  for arg in "$INSTALLED/Contents/MacOS/rime-flow-voice-macos" --core \
    "$INSTALLED/Contents/MacOS/rime-flow-voice" --model "$MODEL" --rime "$RIME"; do
    plutil -insert ProgramArguments -string "$arg" -append "$AGENT"
  done
  if [[ -n $KEEP ]]; then
    mkdir -p "$KEEP"
    chmod 700 "$KEEP"
    plutil -insert ProgramArguments -string --keep -append "$AGENT"
    plutil -insert ProgramArguments -string "$KEEP" -append "$AGENT"
  fi
  plutil -replace StandardErrorPath -string "$LOG" "$AGENT"
  plutil -lint -s "$AGENT"
  "$LAUNCHCTL" bootstrap "gui/$(id -u)" "$AGENT"
  echo "installed; in Squirrel hold right Option to speak (log: $LOG)"
  # A swapped Option and Command moves the trigger to another physical key: say which.
  python3 -B "$ROOT/macos/trigger_key.py" || true
  if [[ -n $KEEP ]]; then echo "saving recordings in $KEEP"; fi
}

case ${1:-} in
  build)
    build "${2:-$ROOT/target/macos/$NAME}"
    ;;
  install)
    if [[ ${2:-} == --keep ]]; then
      KEEP=${3:-"$HOME/Library/Application Support/rime-flow/recordings"}
    elif [[ -n ${2:-} ]]; then
      sed -n '2,13p' "$0" >&2
      exit 2
    fi
    install
    ;;
  uninstall)
    stop
    rm -f "$AGENT"
    rm -rf "$INSTALLED"
    echo "removed $LABEL"
    ;;
  *)
    sed -n '2,13p' "$0" >&2
    exit 2
    ;;
esac
