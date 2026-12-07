#!/bin/sh
# Builds the novyse_audio crate for the architectures of the running target
# and merges them into one static library, which the podspec links into the
# app with `-force_load`.
#
# Runs on macOS, where the Rust targets for the Apple platforms are installed
# with `rustup target add`.
set -e

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd -P)"
CRATE="$(cd "$SCRIPT_DIR/../../rust" && pwd -P)"
OUT="$CRATE/target/framework"
mkdir -p "$OUT"

build() {
  cargo build --release --manifest-path "$CRATE/Cargo.toml" --target "$1"
  echo "$CRATE/target/$1/release/libnovyse_audio.a"
}

libraries=""
if [ "$PLATFORM_NAME" = "macosx" ]; then
  libraries="$(build aarch64-apple-darwin) $(build x86_64-apple-darwin)"
elif [ "$PLATFORM_NAME" = "iphoneos" ]; then
  libraries="$(build aarch64-apple-ios)"
elif [ "$PLATFORM_NAME" = "iphonesimulator" ]; then
  libraries="$(build aarch64-apple-ios-sim) $(build x86_64-apple-ios)"
else
  libraries="$(build aarch64-apple-darwin)"
fi

# shellcheck disable=SC2086
lipo -create $libraries -output "$OUT/libnovyse_audio.a"
