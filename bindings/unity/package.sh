#!/usr/bin/env bash
# Builds the Unity package: package.sh <folder with the libraries> <output.tgz>
# Adds what it finds there: swarmpatch.dll, libswarmpatch.so, libswarmpatch.dylib, LICENSES.txt
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); src=$1
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
p=$tmp/package; mkdir -p "$p/Plugins"
cp "$here"/{package.json,SwarmPatch.Unity.asmdef,SwarmPatchUpdater.cs} "$here/../csharp/SwarmPatch.cs" "$p/"

# In an installed package, Unity ignores files without a .meta. The IDs depend only on the path, so they never change.
meta() { printf 'fileFormatVersion: 2\nguid: %s\n%s\n' "$(printf 'swarmpatch:%s' "$1" | md5sum | cut -c1-32)" "$2" > "$p/$1.meta"; }
plugin() { # file, system name in the editor, build platform, processor
  [ -f "$src/$1" ] || return 0
  cp "$src/$1" "$p/Plugins/"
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
meta package.json "PackageManifestImporter:
  externalObjects: {}"
meta SwarmPatch.Unity.asmdef "AssemblyDefinitionImporter:
  externalObjects: {}"
for f in SwarmPatch.cs SwarmPatchUpdater.cs; do meta $f "MonoImporter:
  serializedVersion: 2
  defaultReferences: []
  executionOrder: 0"; done
meta Plugins "folderAsset: yes
DefaultImporter:
  externalObjects: {}"
text() { cp "$1" "$p/$2"; meta "$2" "TextScriptImporter:
  externalObjects: {}"; }
text "$here/../../LICENSE" LICENSE.md
[ ! -f "$src/LICENSES.txt" ] || text "$src/LICENSES.txt" "Third Party Notices.md"
plugin swarmpatch.dll Windows Win64 x86_64
plugin libswarmpatch.so Linux Linux64 x86_64
plugin libswarmpatch.dylib OSX OSXUniversal AnyCPU
tar -czf "$2" -C "$tmp" package
echo "$2: $(ls "$p/Plugins" | grep -v meta | tr '\n' ' ')"
