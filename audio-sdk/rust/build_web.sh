#!/bin/sh
# Builds the crate for the browser and copies the module into the Flutter
# package's assets, where the `AudioWorklet` instantiates it.
#
#   ./build_web.sh          rebuild assets/novyse_audio.wasm
#
# DeepFilterNet is left out (`--no-default-features`): the browser ships the
# RNNoise node only, and `heavy` degrades to `light` there. Every symbol the
# worklet calls is exported explicitly, so the module is a plain reactor with a
# stable ABI instead of whatever `cdylib` decides to expose.
set -e

crate="$(cd "$(dirname "$0")" && pwd)"
assets="$crate/../flutter/assets"
target=wasm32-unknown-unknown

rustup target add "$target"

RUSTFLAGS="${RUSTFLAGS} \
-C link-arg=--export=nf_alloc \
-C link-arg=--export=nf_free \
-C link-arg=--export=nf_create \
-C link-arg=--export=nf_process_inplace \
-C link-arg=--export=nf_process_s16_inplace \
  -C link-arg=--export=nf_set_mode \
  -C link-arg=--export=nf_set_mode_global \
  -C link-arg=--export=nf_set_filters \
  -C link-arg=--export=nf_set_filters_global \
-C link-arg=--export=nf_global_attach \
-C link-arg=--export=nf_caps \
-C link-arg=--export=nf_reset \
-C link-arg=--export=nf_destroy \
-C link-arg=--export-memory" \
  cargo build --release --target "$target" --no-default-features \
    --manifest-path "$crate/Cargo.toml"

mkdir -p "$assets"
cp "$crate/target/$target/release/novyse_audio.wasm" "$assets/novyse_audio.wasm"
ls -l "$assets/novyse_audio.wasm"
