#!/bin/sh
# Installs DeepFilterNet (the `heavy` noise filter) for Novyse on desktop.
#
#   ./install-dfn.sh              # download the prebuilt library (no toolchain)
#   ./install-dfn.sh --build      # build libdf from upstream sources instead
#   ./install-dfn.sh --dev        # install for the development build
#   ./install-dfn.sh --force      # install again
#   ./install-dfn.sh --dir DIR    # install somewhere else
#
# Either path puts the same two files in <app data>/audio/dfn, inside the folder
# the client already owns: uninstalling the app removes the pack with it.
# The default is the production build; --dev writes to the development one.
set -eu

MODEL_NAME=DeepFilterNet3_onnx.tar.gz
MODEL_SHA=c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616
DFN_COMMIT=7b14b895fe7fc42cab72b4a4c1e49c982bd6404b
DFN_REPO=https://github.com/Rikorose/DeepFilterNet.git

build=0
force=0
dev=0
dest=

usage() { sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
  case "$1" in
    --build) build=1; shift ;;
    --dev) dev=1; shift ;;
    --force) force=1; shift ;;
    --dir)
      [ $# -ge 2 ] || { echo "--dir needs a path" >&2; exit 2; }
      dest=$2; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

os=$(uname -s)
arch=$(uname -m)
case "$os:$arch" in
  Linux:x86_64)
    lib=libdf.so; member=libdeepfilter.so; platform=linux
    wheel_sha=154f15e38a3b114dc51e7a5e524cd719e99f2252200e5f635474db78db9f753e
    wheel=deepfilternet_slim-0.1.0-py3-none-manylinux_2_28_x86_64.whl
    wheel_dir=5f/44/a17bf14f44c331e018847ab0a7c09f5e3c98f38b9b9988c61df35afa9a03 ;;
  Linux:aarch64|Linux:arm64)
    lib=libdf.so; member=libdeepfilter.so; platform=linux
    wheel_sha=4aff696052c40ed73a1b26c5364529222f0ca15de759995e1ce2dea7466be3b8
    wheel=deepfilternet_slim-0.1.0-py3-none-manylinux_2_28_aarch64.whl
    wheel_dir=b8/3f/592927a86731c6f443eb698c00d6049043aed321f4cace7320b38ab4035d ;;
  Darwin:arm64)
    lib=libdf.dylib; member=libdeepfilter.dylib; platform=macos
    wheel_sha=f264539d641d98360af63a715fd444be739bcb0adcdad46322767f955693f189
    wheel=deepfilternet_slim-0.1.0-py3-none-macosx_11_0_arm64.whl
    wheel_dir=9e/74/c34d70b467156048dd020b5edcbb2dc575b2483113b4f842d6c5781a980a ;;
  Darwin:x86_64)
    lib=libdf.dylib; member=libdeepfilter.dylib; platform=macos
    wheel_sha=b27dc594406df865fe4324da1074a7153abd76a24ad082cf8794e082c627b25d
    wheel=deepfilternet_slim-0.1.0-py3-none-macosx_10_15_x86_64.whl
    wheel_dir=4e/9b/0b6fbbc950b60b478c7f01ce1c118c067c8c3bd9a341eec24f4d6ae21776 ;;
  MINGW*:x86_64|MSYS*:x86_64|CYGWIN*:x86_64)
    lib=df.dll; member=deepfilter.dll; platform=windows
    wheel_sha=de8f866bebdb52b41026aee3be2ee081bb8bfeabf371e642c487950f469fa777
    wheel=deepfilternet_slim-0.1.0-py3-none-win_amd64.whl
    wheel_dir=ec/a6/7b35f6b960494f2081bb340e97d584e99aa27b2eaafd77d5d270bac16176 ;;
  MINGW*:aarch64|MINGW*:arm64|MSYS*:aarch64|MSYS*:arm64|CYGWIN*:aarch64|CYGWIN*:arm64)
    echo "Windows on ARM has no prebuilt wheel: rerun with --build." >&2
    exit 1 ;;
  *)
    echo "unsupported platform: $os $arch" >&2
    exit 1 ;;
esac
wheel_url="https://files.pythonhosted.org/packages/$wheel_dir/$wheel"

if [ -z "$dest" ]; then
  case "$platform" in
    linux)
      # path_provider_linux: $XDG_DATA_HOME/<application id>.
      if [ "$dev" -eq 1 ]; then id=com.novyse.dev.novyse; else id=com.novyse.novyse; fi
      dest="${XDG_DATA_HOME:-$HOME/.local/share}/$id/audio/dfn" ;;
    macos)
      # path_provider_foundation: Application Support/<bundle id>.
      if [ "$dev" -eq 1 ]; then id=com.novyse.dev; else id=com.novyse; fi
      dest="$HOME/Library/Application Support/$id/audio/dfn" ;;
    windows)
      # path_provider_windows: Roaming AppData\CompanyName\ProductName.
      # Git Bash may report a native path (C:\Users\...) with backslashes.
      if [ "$dev" -eq 1 ]; then product=Novyse.dev; else product=Novyse; fi
      win_roaming="${APPDATA:-$USERPROFILE/AppData/Roaming}"
      dest="$(printf '%s' "$win_roaming" | sed 's|\\|/|g')/Novyse/$product/audio/dfn" ;;
  esac
fi

if [ -f "$dest/$lib" ] && [ -f "$dest/$MODEL_NAME" ] && [ "$force" -eq 0 ]; then
  echo "DeepFilterNet is already installed in:"
  echo "  $dest"
  echo "Use --force to install it again."
  exit 0
fi

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1" | cut -d' ' -f1
  else echo ""; fi
}

extract_zip() {
  if command -v unzip >/dev/null 2>&1; then unzip -q -o "$1" -d "$2"
  elif command -v python3 >/dev/null 2>&1; then python3 -m zipfile -e "$1" "$2"
  elif tar -tf "$1" >/dev/null 2>&1; then tar -xf "$1" -C "$2"
  else echo "need unzip, python3 or bsdtar to extract the archive" >&2; exit 1; fi
}

work="$(mktemp -d "${TMPDIR:-/tmp}/novyse-dfn.XXXXXX")"
trap 'rm -rf "$work"' EXIT INT TERM
mkdir -p "$dest" "$work/x"

if [ "$build" -eq 1 ]; then
  command -v cargo >/dev/null 2>&1 || {
    echo "cargo not found. Install Rust from https://rustup.rs," >&2
    echo "on Windows also 'Desktop development with C++' (Visual Studio Build Tools)." >&2
    exit 1
  }
  command -v git >/dev/null 2>&1 || { echo "git not found." >&2; exit 1; }

  echo "1/3  fetching libdf ..."
  git init -q "$work/src"
  git -C "$work/src" remote add origin "$DFN_REPO"
  git -C "$work/src" fetch -q --depth 1 origin "$DFN_COMMIT" 2>/dev/null ||
    git -C "$work/src" fetch -q origin "$DFN_COMMIT"
  git -C "$work/src" checkout -q FETCH_HEAD

  echo "2/3  building (a few minutes, ~1 GB of scratch space) ..."
  ( cd "$work/src" && cargo build --lib --release -p deep_filter \
      --features "capi,default-model,tract" )
  cp "$work/src/target/release/$lib" "$work/$lib"
  cp "$work/src/$MODEL_NAME" "$work/$MODEL_NAME" 2>/dev/null || true
  if [ ! -f "$work/$MODEL_NAME" ]; then
    echo "3/3  fetching the model ..."
    curl -fsSL -o "$work/$MODEL_NAME" \
      "https://raw.githubusercontent.com/Rikorose/DeepFilterNet/main/models/$MODEL_NAME"
  fi
  source_note="upstream $DFN_COMMIT, built locally"
else
  echo "1/3  downloading the prebuilt library ($wheel) ..."
  curl -fsSL -o "$work/$wheel" "$wheel_url"

  actual=$(sha256 "$work/$wheel")
  if [ -n "$actual" ] && [ "$actual" != "$wheel_sha" ]; then
    echo "checksum mismatch: got $actual" >&2
    echo "expected $wheel_sha" >&2
    exit 1
  fi

  echo "2/3  extracting ..."
  extract_zip "$work/$wheel" "$work/x"
  cp "$work/x/deepfilternet_slim/_native/$member" "$work/$lib"
  cp "$work/x/deepfilternet_slim/_models/$MODEL_NAME" "$work/$MODEL_NAME"

  echo "3/3  checking the model ..."
  source_note="pypi deepfilternet-slim 0.1.0 ($wheel)"
fi

actual=$(sha256 "$work/$MODEL_NAME")
if [ -n "$actual" ] && [ "$actual" != "$MODEL_SHA" ]; then
  echo "model checksum mismatch: got $actual" >&2
  echo "expected $MODEL_SHA" >&2
  exit 1
fi

echo "installing to $dest ..."
cp "$work/$lib" "$dest/$lib"
# Never strip on macOS: it invalidates the dylib's code signature.
if [ "$platform" = "linux" ]; then
  strip --strip-unneeded "$dest/$lib" 2>/dev/null || true
fi
chmod +x "$dest/$lib" 2>/dev/null || true
cp "$work/$MODEL_NAME" "$dest/$MODEL_NAME"
if [ "$build" -eq 1 ]; then
  for f in "$work/src"/LICENSE*; do [ -f "$f" ] && cp "$f" "$dest/"; done
else
  for f in "$work/x/deepfilternet_slim/_licenses/"*; do [ -f "$f" ] && cp "$f" "$dest/"; done
  for f in "$work/x/"*.dist-info/licenses/NOTICE; do [ -f "$f" ] && cp "$f" "$dest/"; done
fi

cat > "$dest/provenance.json" <<EOF
{
  "component": "DeepFilterNet (libdf + DFN3 model)",
  "source": "$source_note",
  "library": "$lib",
  "library_bytes": $(wc -c < "$dest/$lib" | tr -d ' '),
  "model": "$MODEL_NAME",
  "model_sha256": "$MODEL_SHA",
  "license": "MIT OR Apache-2.0"
}
EOF

echo
echo "DeepFilterNet installed in:"
echo "  $dest"
echo
echo "Restart Novyse, then Settings -> Comms -> Voice -> DeepFilterNet."
echo "The library is loaded once at startup: if the app was open, restart it."
