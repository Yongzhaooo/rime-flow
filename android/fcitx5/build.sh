#!/usr/bin/env bash
# Build the single Rime Flow APK: pinned fcitx5-android + flow.patch + bundled Wanxiang data.
#   android/fcitx5/build.sh            build the APK
#   android/fcitx5/build.sh --prepare  only prepare the source tree
# Needs ANDROID_HOME, JDK 17+, Rust with the Android target, gettext and extra-cmake-modules.
set -euo pipefail

HERE=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd -- "$HERE/../.." && pwd)
SRC=${RIME_FLOW_SOURCE_DIR:-"$ROOT/.work/f5a-src"}
OUT=${RIME_FLOW_ANDROID_OUT_DIR:-"$ROOT/.work/android-out"}
CACHE=${RIME_FLOW_BUILD_CACHE:-"$ROOT/.work/f5a-build"}
export BUILD_ABI=${BUILD_ABI:-arm64-v8a}
NDK_VERSION=28.0.13004108
LUA_VERSION=5.4.7
LUA_SHA256=9fbf5e28ef86c69858f6d3d34eccc32e911c1a28b4120ff3e84aaa70cfbf1e30
# shellcheck source=source.lock
source "$HERE/source.lock"

case $BUILD_ABI in
  arm64-v8a) TARGET=aarch64-linux-android ;;
  x86_64) TARGET=x86_64-linux-android ;;
  *) echo "unsupported BUILD_ABI: $BUILD_ABI" >&2; exit 2 ;;
esac

# Without a commit, an earlier download stopped halfway; -f replaces what it left behind.
if [[ ! -e $SRC ]] || { [[ -e $SRC/.git ]] && ! git -C "$SRC" rev-parse -q --verify HEAD >/dev/null; }; then
  git init -q "$SRC"
  git -C "$SRC" fetch -q --depth 1 "$UPSTREAM_REPOSITORY" "$UPSTREAM_COMMIT"
  git -C "$SRC" checkout -q -f --detach FETCH_HEAD
fi
[[ $(git -C "$SRC" rev-parse HEAD) == "$UPSTREAM_COMMIT" ]] ||
  { echo "$SRC is not at $UPSTREAM_COMMIT" >&2; exit 1; }
if [[ -z $(git -C "$SRC" diff --name-only --ignore-submodules) ]]; then
  git -C "$SRC" apply --intent-to-add "$HERE/flow.patch"
elif ! git -C "$SRC" diff --ignore-submodules --binary | cmp -s - "$HERE/flow.patch"; then
  echo "$SRC has changes that differ from flow.patch" >&2; exit 1
fi
git -C "$SRC" submodule update -q --init --recursive --depth 1 --jobs 8 \
  lib plugin/rime/src/main/cpp/fcitx5-rime
[[ ${1:-} == --prepare ]] && exit 0

: "${ANDROID_HOME:?ANDROID_HOME is not set}"
NDK_BIN="$ANDROID_HOME/ndk/$NDK_VERSION/toolchains/llvm/prebuilt/linux-x86_64/bin"
CC="$NDK_BIN/${TARGET}24-clang"
[[ -x $CC ]] || { echo "NDK $NDK_VERSION is missing under $ANDROID_HOME" >&2; exit 2; }
mkdir -p "$CACHE" "$OUT"

# The mixed-input library links the same Lua release as the engine that loads it.
LUA_DIR="$CACHE/lua-$BUILD_ABI"
if [[ ! -f $LUA_DIR/liblua54.a ]]; then
  tarball="$CACHE/lua-$LUA_VERSION.tar.gz"
  [[ -f $tarball ]] || { curl -fsSL "https://www.lua.org/ftp/lua-$LUA_VERSION.tar.gz" -o "$tarball.tmp"; mv "$tarball.tmp" "$tarball"; }
  printf '%s  %s\n' "$LUA_SHA256" "$tarball" | sha256sum --check --quiet
  rm -rf "$LUA_DIR"; mkdir -p "$LUA_DIR"
  tar -xzf "$tarball" -C "$LUA_DIR" --strip-components=1
  make -s -C "$LUA_DIR/src" -j"$(nproc)" liblua.a CC="$CC" AR="$NDK_BIN/llvm-ar rcu" \
    RANLIB="$NDK_BIN/llvm-ranlib" MYCFLAGS="-DLUA_USE_POSIX -fPIC"
  cp "$LUA_DIR/src/liblua.a" "$LUA_DIR/liblua54.a"
fi
linker="CARGO_TARGET_$(tr 'a-z-' 'A-Z_' <<<"$TARGET")_LINKER"
(cd "$ROOT" && env "$linker=$CC" MIXED_LUA54_LIB="$LUA_DIR" \
  cargo build --locked --release --lib --target "$TARGET" --target-dir "$CACHE/target")
rm -rf "$SRC/app/src/main/jniLibs"
install -Dm755 "$CACHE/target/$TARGET/release/librime_mixed_input.so" \
  "$SRC/app/src/main/jniLibs/$BUILD_ABI/librime_mixed_input.so"

# The engine itself, newer than the prebuilt one.
export SRC CACHE HERE NDK_VERSION
"$HERE/build-librime.sh"

# Offline speech: our JNI library plus the sherpa-onnx libraries its build downloads.
(cd "$ROOT/voice/android" && env "$linker=$CC" \
  cargo build --locked --release --target "$TARGET" --target-dir "$CACHE/voice")
install -m755 "$CACHE/voice/$TARGET/release/"lib{rime_flow_voice_android,sherpa-onnx-c-api,onnxruntime}.so \
  "$SRC/app/src/main/jniLibs/$BUILD_ABI/"

# Wanxiang (CC BY 4.0), the generated word lists and the sentence model (Apache 2.0); all
# downloads are hash-checked.
python3 -B "$ROOT/tools/bootstrap.py" --work-dir "$CACHE/data" --data-dir "$CACHE/words" --force
DATA="$SRC/app/src/main/assets/usr/share/rime-data"
rm -rf "$DATA"; mkdir -p "$DATA/mixed-input"
cp -r "$CACHE/data/wanxiang-src/." "$DATA/"
# Nine-key schemas are not offered on this keyboard.
rm -f "$DATA"/*_t9*.yaml "$DATA/custom_phrase.txt"
cp "$CACHE"/words/{english.tsv,pinyin.tsv,sentence.model} "$ROOT/data/segment.params" "$DATA/mixed-input/"
# Keep the manual picker, not automatic emoji suggestions. Remove the named Wanxiang
# filter from the bundled copy, so even an old saved `emoji` switch can't re-enable it.
sed -i '/^[[:space:]]*- simplifier@emoji[[:space:]]/d' "$DATA/wanxiang.schema.yaml"
cp "$ROOT"/lua/mixed_{split,hooks,recent,rank,revise_menu}.lua "$DATA/lua/"
# named one by one: a missing file must stop the build, not fall back to Wanxiang's own copy
cp "$ROOT/data/mixed_birds.dict.yaml" \
  "$HERE"/rime/{default.custom,wanxiang.custom,custom_phrase.dict}.yaml "$DATA/"

export BUILD_VERSION_CODE=${BUILD_VERSION_CODE:-$(git -C "$ROOT" rev-list --count HEAD)}
if [[ -z ${BUILD_VERSION_NAME:-} ]]; then
  tag=$(git -C "$ROOT" describe --tags --exact-match --match 'v*' 2>/dev/null || true)
  BUILD_VERSION_NAME=${tag#v}
fi
export BUILD_VERSION_NAME=${BUILD_VERSION_NAME:-dev-$(git -C "$ROOT" rev-parse --short HEAD)}
rm -rf "$SRC/app/build/outputs/apk/release"
# shellcheck disable=SC2086 # GRADLE_ARGS may hold several arguments
(cd "$SRC" && ./gradlew --console=plain ${GRADLE_ARGS:-} :app:assembleRelease)
apk=$(find "$SRC/app/build/outputs/apk/release" -name "*$BUILD_ABI*.apk" -print -quit)
[[ -n $apk ]] || { echo 'no APK was produced' >&2; exit 1; }
dest="$OUT/rime-flow-android-${BUILD_ABI%%-*}.apk"
cp "$apk" "$dest"
(cd "$OUT" && sha256sum "$(basename "$dest")" | tee "$(basename "$dest").sha256")
