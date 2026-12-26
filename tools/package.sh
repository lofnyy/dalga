#!/usr/bin/env bash
# Prepares the files and the notes for the Releases page: package.sh <version> <source> <output folder> <notes file>
# The source holds the output of build.sh from the three systems: dist-Windows, dist-Linux, dist-macOS
set -euo pipefail
notes=$PWD/$4; version=$1; src=$(cd "$2" && pwd); mkdir -p "$3"; out=$(cd "$3" && pwd); root=$(cd "$(dirname "$0")/.." && pwd)
for f in Cargo.toml bindings/unity/package.json; do
  grep -q "version\"\?\( =\|:\) \"$version\"" "$root/$f" || { echo "ERROR: the version in $f is not $version"; exit 1; }
done
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
p="$tmp/swarmpatch-$version"; mkdir -p "$p"/{windows-x64,linux-x64,macos} "$tmp/unity"
cp "$src"/dist-Windows/{swarmpatch.dll,swarmpatch.dll.lib,swarmpatch-cli.exe} "$p/windows-x64/"
cp "$src"/dist-Linux/{libswarmpatch.so,swarmpatch-cli} "$p/linux-x64/"
cp "$src"/dist-macOS/{libswarmpatch.dylib,swarmpatch-cli} "$p/macos/"
chmod +x "$p"/{linux-x64,macos}/swarmpatch-cli
cp -r "$root"/bindings/{python,csharp,node,c} "$root/LICENSE" "$p/"
python3 "$root/tools/licenses.py" > "$p/LICENSES.txt"
cat > "$p/README.txt" <<M
SwarmPatch $version
https://github.com/lofnyy/swarmpatch

The library that goes next to your program:
  windows-x64/swarmpatch.dll      linux-x64/libswarmpatch.so      macos/libswarmpatch.dylib

The file to add to your project:
  python/swarmpatch.py      csharp/SwarmPatch.cs      node/swarmpatch.js
  c/swarmpatch.h (Visual C++: windows-x64/swarmpatch.dll.lib)

The tool that stays with you (never give it to your users): swarmpatch-cli
  swarmpatch-cli keygen                                             creates your signing key
  swarmpatch-cli publish <folder> --app <app> --version <version>   publishes a version
  swarmpatch-cli serve                                              runs the update server

Step-by-step guide: https://github.com/lofnyy/swarmpatch#quick-start
M
(cd "$tmp" && zip -qr "$out/swarmpatch-$version.zip" "swarmpatch-$version")
cp "$p"/{windows-x64/swarmpatch.dll,linux-x64/libswarmpatch.so,macos/libswarmpatch.dylib,LICENSES.txt} "$tmp/unity/"
bash "$root/bindings/unity/package.sh" "$tmp/unity" "$out/swarmpatch-unity-$version.tgz"
(cd "$out" && sha256sum swarmpatch-* > SHA256SUMS.txt && cat SHA256SUMS.txt && ls -l)

# The release notes: this version's section of CHANGELOG.md and a description of the files.
awk -v s="## $version" 'index($0, "## ") == 1 { on = index($0, s) == 1; next } on' "$root/CHANGELOG.md" > "$notes"
[ -s "$notes" ] || { echo "ERROR: CHANGELOG.md has no section for $version"; exit 1; }
cat >> "$notes" <<M

### Which file do I need?

| File | Contents |
|---|---|
| \`swarmpatch-$version.zip\` | Everything: the libraries for Windows, Linux and macOS, the Python, C#, Node.js and C files, and \`swarmpatch-cli\` |
| \`swarmpatch-unity-$version.tgz\` | The Unity package. To publish your game, you also need \`swarmpatch-cli\` from the zip file. |
| \`SHA256SUMS.txt\` | Checksums for verifying your download |

Get started: [Quick start](https://github.com/lofnyy/swarmpatch/blob/v$version/README.md#quick-start) · [Integration guide](https://github.com/lofnyy/swarmpatch/blob/v$version/docs/integration.md) · [Publishing and hosting](https://github.com/lofnyy/swarmpatch/blob/v$version/docs/publishing.md)
M
