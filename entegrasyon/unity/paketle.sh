#!/usr/bin/env bash
# Unity paketini hazırlar: paketle.sh <kütüphanelerin klasörü> <çıktı.tgz>
# Klasörde bulunanlar eklenir: dalga.dll, libdalga.so, libdalga.dylib, LISANSLAR.txt
set -euo pipefail
burada=$(cd "$(dirname "$0")" && pwd)
is=$(mktemp -d); trap 'rm -rf "$is"' EXIT
p=$is/package; mkdir -p "$p/Plugins"
cp "$burada"/{package.json,Dalga.Unity.asmdef,DalgaGuncelleyici.cs} "$burada/../csharp/Dalga.cs" "$p/"

# Unity, hazır paketteki .meta'sı olmayan dosyayı yok sayar. Numaralar yola göre hep aynı çıkar.
meta() { printf 'fileFormatVersion: 2\nguid: %s\n%s\n' "$(printf 'dalga:%s' "$1" | md5sum | cut -c1-32)" "$2" > "$p/$1.meta"; }
eklenti() { # dosya, editördeki sistem adı, oyun platformu
  [ -f "$kaynak/$1" ] || return 0
  cp "$kaynak/$1" "$p/Plugins/"
  meta "Plugins/$1" "PluginImporter:
  serializedVersion: 2
  isPreloaded: 0
  platformData:
  - first:
      Any: 
    second:
      enabled: 0
      settings: {}
  - first:
      Editor: Editor
    second:
      enabled: 1
      settings:
        CPU: ${4}
        OS: $2
  - first:
      Standalone: $3
    second:
      enabled: 1
      settings:
        CPU: ${4}"
}
kaynak=$1
meta package.json "PackageManifestImporter:
  externalObjects: {}"
meta Dalga.Unity.asmdef "AssemblyDefinitionImporter:
  externalObjects: {}"
for f in Dalga.cs DalgaGuncelleyici.cs; do meta $f "MonoImporter:
  serializedVersion: 2
  defaultReferences: []
  executionOrder: 0"; done
meta Plugins "folderAsset: yes
DefaultImporter:
  externalObjects: {}"
metin() { cp "$1" "$p/$2"; meta "$2" "TextScriptImporter:
  externalObjects: {}"; }
metin "$burada/../../LICENSE" LICENSE.md
[ ! -f "$kaynak/LISANSLAR.txt" ] || metin "$kaynak/LISANSLAR.txt" "Third Party Notices.md"
eklenti dalga.dll Windows Win64 x86_64
eklenti libdalga.so Linux Linux64 x86_64
eklenti libdalga.dylib OSX OSXUniversal AnyCPU
tar -czf "$2" -C "$is" package
echo "$2: $(ls "$p/Plugins" | grep -v meta | tr '\n' ' ')"
