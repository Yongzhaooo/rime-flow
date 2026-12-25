#!/usr/bin/env bash
# Build the Squirrel plugin as a universal (arm64 + x86_64) library at
# target/release/librime_mixed_input.dylib, where tools/install.py looks for it.
# Needs Rust with both Apple targets: rustup target add aarch64-apple-darwin x86_64-apple-darwin
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

# Keep the build machine's home and checkout paths out of panic messages in the library.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$PWD=."
targets=(aarch64-apple-darwin x86_64-apple-darwin)
for target in "${targets[@]}"; do
  # Only the library: the mixed-query tool must not link Squirrel's Lua.
  cargo build --locked --release --lib --features squirrel --target "$target"
done
mkdir -p target/release
out=target/release/librime_mixed_input.dylib
lipo -create "target/${targets[0]}/release/librime_mixed_input.dylib" \
  "target/${targets[1]}/release/librime_mixed_input.dylib" -output "$out"

# The library must take Lua from Squirrel and nothing else outside the system.
expected=$(printf '%s\n' @rpath/librime-lua.dylib /usr/lib/libSystem.B.dylib /usr/lib/libiconv.2.dylib | sort)
for target in "${targets[@]}"; do
  lib=target/$target/release/librime_mixed_input.dylib
  deps=$(otool -L "$lib" | tail -n +3 | awk '{print $1}' | sort)
  if [[ $deps != "$expected" ]]; then
    printf 'unexpected libraries in %s:\n%s\n' "$lib" "$deps" >&2
    exit 1
  fi
done
if grep -q -- "$HOME" < <(strings "$out"); then
  echo "$out still names $HOME" >&2
  exit 1
fi
echo "built $out ($(lipo -archs "$out"))"
