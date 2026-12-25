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
cat > "$p/OKUBENI.txt" <<M
Dalga $surum
https://github.com/lofnyy/dalga

Programınızın yanına koyacağınız kütüphane:
  windows-x64/dalga.dll      linux-x64/libdalga.so      macos/libdalga.dylib

Projenize ekleyeceğiniz dosya:
  python/dalga.py      csharp/Dalga.cs      node/dalga.js      c/dalga.h (Visual C++: windows-x64/dalga.dll.lib)

Yalnızca sizde duracak uygulama (kullanıcılara vermeyin): dalga-yayinci
  dalga-yayinci anahtar
  dalga-yayinci yayinla <klasör> --uygulama <ad> --surum <sürüm>
  dalga-yayinci sunucu

Adım adım anlatım: https://github.com/lofnyy/dalga#hızlı-başlangıç
M
(cd "$is" && zip -qr "$cikti/dalga-$surum.zip" "dalga-$surum")
cp "$p"/{windows-x64/dalga.dll,linux-x64/libdalga.so,macos/libdalga.dylib,LISANSLAR.txt} "$is/unity/"
bash "$kok/entegrasyon/unity/paketle.sh" "$is/unity" "$cikti/dalga-unity-$surum.tgz"
(cd "$cikti" && sha256sum dalga-* > SHA256SUMS.txt && cat SHA256SUMS.txt && ls -l)

# Yayının açıklaması: CHANGELOG.md'nin bu sürüme ait bölümü ve dosyaların tanıtımı.
awk -v s="## $surum" 'index($0, "## ") == 1 { yaz = index($0, s) == 1; next } yaz' "$kok/CHANGELOG.md" > "$notlar"
[ -s "$notlar" ] || { echo "HATA: CHANGELOG.md içinde $surum bölümü yok"; exit 1; }
cat >> "$notlar" <<M

### Hangi dosyayı indirmeliyim?

| Dosya | İçinde ne var? |
|---|---|
| \`dalga-$surum.zip\` | Her şey: Windows, Linux ve macOS kütüphaneleri, Python, C#, Node.js ve C dosyaları, \`dalga-yayinci\` |
| \`dalga-unity-$surum.tgz\` | Unity paketi. Yayınlamak için zip'teki \`dalga-yayinci\` de gerekir. |
| \`SHA256SUMS.txt\` | İndirdiğiniz dosyaları doğrulamak için |

Başlamak için: [Hızlı başlangıç](https://github.com/lofnyy/dalga#hızlı-başlangıç) · [Dil rehberleri](https://github.com/lofnyy/dalga/blob/v$surum/docs/entegrasyon.md) · [Yayınlama ve sunucu](https://github.com/lofnyy/dalga/blob/v$surum/docs/yayinlama.md)
M
