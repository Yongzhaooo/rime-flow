#!/usr/bin/env bash
# The checks to run before a commit; CI runs the same script. Needs Rust, uv and, on Linux, libpulse.
# Typing in a real engine is covered by eval/check_commit.py, which CI runs with Weasel on Windows.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
step() { printf '\n== %s\n' "$*"; }

if [[ ${1:-} == android ]]; then
  shift
  exec android/fcitx5/test/run.sh "$@"
fi

step 'Workflows and shell scripts'
uv run -q --no-project --with actionlint-py==1.7.7.23 --with shellcheck-py==0.10.0.1 bash -c \
  'actionlint && shellcheck -x -P android/fcitx5 -P android \
    android/*.sh android/fcitx5/*.sh android/fcitx5/test/*.sh eval/*.sh macos/*.sh tools/*.sh voice/*.sh windows/*.sh'

step 'Plugin'
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
# Only Squirrel's Lua can satisfy this library, so it is linted, not loaded.
if [[ $(uname -s) == Darwin ]]; then
  cargo clippy --locked --lib --features squirrel -- -D warnings
fi

step 'Voice core'
(cd voice/core && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked)

# Built for this machine, sharing what the core just built. No JVM is started.
step 'Voice bridge for Android'
(cd voice/android && cargo fmt --check &&
  cargo clippy --locked --all-targets --target-dir ../core/target -- -D warnings &&
  cargo test --locked --target-dir ../core/target)

# It runs the Windows frontend's session logic; getpeereid makes it macOS only.
if [[ $(uname -s) == Darwin ]]; then
  step 'Voice agent for macOS'
  (cd voice/macos && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked)
fi

# Its Windows-only code is unused elsewhere, so clippy would only report that.
step 'Voice frontend for Windows'
(cd voice/windows && cargo fmt --check && cargo test --locked)

step 'Python'
uv run -q --no-project --with pypinyin==0.55.0 --with psutil python -B -m unittest discover -s tests
