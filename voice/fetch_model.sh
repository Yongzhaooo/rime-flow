#!/usr/bin/env bash
# Downloads the X-ASR 480 ms Chinese-English streaming model (Apache-2.0, 134 MB to download).
#   fetch_model.sh TARGET_DIR
set -euo pipefail
name=sherpa-onnx-x-asr-480ms-streaming-zipformer-transducer-zh-en-punct-int8-2026-06-05
sha256=fa5f63d618e5a01526e275a358bb7772e403f84808a4769fba52cffd8160bf74
target=${1:?usage: fetch_model.sh TARGET_DIR}
[ ! -e "$target" ] || { echo "already exists: $target" >&2; exit 1; }
work=$(mktemp -d); staging=; trap 'rm -rf "$work" ${staging:+"$staging"}' EXIT
curl -fL --retry 3 -o "$work/model.tar.bz2" \
  "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/$name.tar.bz2"
echo "$sha256  $work/model.tar.bz2" | sha256sum -c -
tar -xjf "$work/model.tar.bz2" -C "$work"
# Copied next to the target and moved in only when complete, so an interrupted copy never looks
# installed. The inner directory has normal permissions; mktemp's own is private.
parent=$(dirname "$target"); mkdir -p "$parent"
staging=$(mktemp -d "$parent/.voice-model.XXXXXX"); mkdir "$staging/model"
cp "$work/$name"/{encoder*.onnx,decoder*.onnx,joiner*.onnx,tokens.txt,bpe.model,README.md} "$staging/model/"
mv "$staging/model" "$target"
echo "model ready: $target"
