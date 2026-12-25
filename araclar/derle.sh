#!/usr/bin/env bash
# Dağıtılacak kütüphaneyi ve yayıncı uygulamasını derleyip bir klasöre koyar: derle.sh <klasör>
# `cargo build` da çalışır, ama kütüphane bu biçimde derlenince daha küçük olur.
set -euo pipefail
mkdir -p "$1"; cikti=$(cd "$1" && pwd); cd "$(dirname "$0")/.."
derle() {
  cargo rustc --release --locked -p dalga --lib --crate-type cdylib "$@"
  cargo build --release --locked -p dalga-yayinci "$@"
}
if [ "$(uname)" = Darwin ]; then
  # Hem Apple hem Intel işlemcili Mac'lerde çalışan tek dosya.
  for h in aarch64 x86_64; do rustup target add $h-apple-darwin; derle --target $h-apple-darwin; done
  for f in libdalga.dylib dalga-yayinci; do
    lipo -create -output "$cikti/$f" target/{aarch64,x86_64}-apple-darwin/release/$f
    codesign -s - -f "$cikti/$f"
  done
else
  derle
  for f in dalga.dll dalga.dll.lib libdalga.so dalga-yayinci dalga-yayinci.exe; do
    [ ! -f "target/release/$f" ] || cp "target/release/$f" "$cikti/"
  done
fi
if grep -lsa VCRUNTIME "$cikti"/*; then echo "HATA: Visual C++ paketi kurulu olmayan bilgisayarda açılmaz"; exit 1; fi
ls -l "$cikti"
