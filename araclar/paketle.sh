#!/usr/bin/env bash
# Releases sayfasına konacak dosyaları ve notları hazırlar: paketle.sh <sürüm> <kaynak> <çıktı klasörü> <not dosyası>
# Kaynakta derle.sh'nin üç sistemdeki çıktısı durur: ikili-Windows, ikili-Linux, ikili-macOS
set -euo pipefail
notlar=$PWD/$4; surum=$1; kaynak=$(cd "$2" && pwd); mkdir -p "$3"; cikti=$(cd "$3" && pwd); kok=$(cd "$(dirname "$0")/.." && pwd)
for f in Cargo.toml entegrasyon/unity/package.json; do
  grep -q "version\"\?\( =\|:\) \"$surum\"" "$kok/$f" || { echo "HATA: $f içindeki sürüm $surum değil"; exit 1; }
done
is=$(mktemp -d); trap 'rm -rf "$is"' EXIT
p="$is/dalga-$surum"; mkdir -p "$p"/{windows-x64,linux-x64,macos} "$is/unity"
cp "$kaynak"/ikili-Windows/{dalga.dll,dalga.dll.lib,dalga-yayinci.exe} "$p/windows-x64/"
cp "$kaynak"/ikili-Linux/{libdalga.so,dalga-yayinci} "$p/linux-x64/"
cp "$kaynak"/ikili-macOS/{libdalga.dylib,dalga-yayinci} "$p/macos/"
chmod +x "$p"/{linux-x64,macos}/dalga-yayinci
cp -r "$kok"/entegrasyon/{python,csharp,node,c} "$kok/LICENSE" "$p/"
python3 "$kok/araclar/lisanslar.py" > "$p/LISANSLAR.txt"
cat > "$p/README.txt" <<M
Dalga $surum
https://github.com/lofnyy/dalga

The library that goes next to your program:
  windows-x64/dalga.dll      linux-x64/libdalga.so      macos/libdalga.dylib

The file to add to your project:
  python/dalga.py      csharp/Dalga.cs      node/dalga.js      c/dalga.h (Visual C++: windows-x64/dalga.dll.lib)

The tool that stays with you (never give it to your users): dalga-yayinci
  dalga-yayinci anahtar                                               creates your signing key
  dalga-yayinci yayinla <folder> --uygulama <app> --surum <version>   publishes a version
  dalga-yayinci sunucu                                                runs the update server

Step-by-step guide: https://github.com/lofnyy/dalga#quick-start
M
(cd "$is" && zip -qr "$cikti/dalga-$surum.zip" "dalga-$surum")
cp "$p"/{windows-x64/dalga.dll,linux-x64/libdalga.so,macos/libdalga.dylib,LISANSLAR.txt} "$is/unity/"
bash "$kok/entegrasyon/unity/paketle.sh" "$is/unity" "$cikti/dalga-unity-$surum.tgz"
(cd "$cikti" && sha256sum dalga-* > SHA256SUMS.txt && cat SHA256SUMS.txt && ls -l)

# Yayının açıklaması: CHANGELOG.md'nin bu sürüme ait bölümü ve dosyaların tanıtımı.
awk -v s="## $surum" 'index($0, "## ") == 1 { yaz = index($0, s) == 1; next } yaz' "$kok/CHANGELOG.md" > "$notlar"
[ -s "$notlar" ] || { echo "HATA: CHANGELOG.md içinde $surum bölümü yok"; exit 1; }
cat >> "$notlar" <<M

### Which file do I need?

| File | Contents |
|---|---|
| \`dalga-$surum.zip\` | Everything: the libraries for Windows, Linux and macOS, the Python, C#, Node.js and C files, and \`dalga-yayinci\` |
| \`dalga-unity-$surum.tgz\` | The Unity package. To publish your game, you also need \`dalga-yayinci\` from the zip file. |
| \`SHA256SUMS.txt\` | Checksums for verifying your download |

Get started: [Quick start](https://github.com/lofnyy/dalga/blob/v$surum/README.md#quick-start) · [Integration guide](https://github.com/lofnyy/dalga/blob/v$surum/docs/integration.md) · [Publishing and hosting](https://github.com/lofnyy/dalga/blob/v$surum/docs/publishing.md)
M
