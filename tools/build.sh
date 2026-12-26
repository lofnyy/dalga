#!/usr/bin/env bash
# Builds the library and the command-line tool for distribution and puts them into a folder: build.sh <folder>
# `cargo build` works as well, but built this way the library is smaller.
set -euo pipefail
mkdir -p "$1"; out=$(cd "$1" && pwd); cd "$(dirname "$0")/.."
build() {
  cargo rustc --release --locked -p swarmpatch --lib --crate-type cdylib "$@"
  cargo build --release --locked -p swarmpatch-cli "$@"
}
if [ "$(uname)" = Darwin ]; then
  # A single file that runs on Macs with Apple and with Intel processors.
  for a in aarch64 x86_64; do rustup target add $a-apple-darwin; build --target $a-apple-darwin; done
  for f in libswarmpatch.dylib swarmpatch-cli; do
    lipo -create -output "$out/$f" target/{aarch64,x86_64}-apple-darwin/release/$f
    codesign -s - -f "$out/$f"
  done
else
  build
  for f in swarmpatch.dll swarmpatch.dll.lib libswarmpatch.so swarmpatch-cli swarmpatch-cli.exe; do
    [ ! -f "target/release/$f" ] || cp "target/release/$f" "$out/"
  done
fi
if grep -lsa VCRUNTIME "$out"/*; then echo "ERROR: this wouldn't start on computers without the Visual C++ package"; exit 1; fi
ls -l "$out"
