#!/usr/bin/env bash
# Opens real programs written in Python, Node.js, C and C#, lets them update themselves and checks that
# they come back as the new version: programs.sh <output folder of tools/build.sh>
# Languages that aren't installed on this computer are skipped.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd); dist=$(cd "$1" && pwd)
tmp=$(mktemp -d); cd "$tmp"
trap 'kill $(jobs -p) 2>/dev/null || true; cd /; rm -rf "$tmp" 2>/dev/null || true' EXIT
CLI="$dist/swarmpatch-cli"; [ -f "$CLI" ] || CLI+=.exe
case "$(uname)" in Darwin) LIBRARY=libswarmpatch.dylib;; Linux) LIBRARY=libswarmpatch.so;; *) LIBRARY=swarmpatch.dll; X=.exe;; esac
X=${X:-}; P="$root/e2e/programs"; B="$root/bindings"; PORT=${PORT:-8795}
has() { command -v "$1" > /dev/null 2>&1; }
PY=python3; has pythonw && PY=python

CONFIG="http://127.0.0.1:$PORT $("$CLI" keygen k.secret | grep -o '[0-9a-f]\{64\}')"
apps=()
prepare() { # name, version: the files that every program needs
  mkdir -p "$1$2"; echo "$CONFIG" > "$1$2/config.txt"; echo "$2" > "$1$2/version.txt"
  head -c 3000000 /dev/urandom > "$1$2/data.bin"; cp "$dist/$LIBRARY" "$1$2/"
}
if has $PY; then
  apps+=(python); for v in 1 2; do prepare python $v; cp "$P/program.py" "$B/python/swarmpatch.py" python$v/; done
fi
if has node; then
  apps+=(node); for v in 1 2; do prepare node $v; cp "$P/program.js" "$B/node/swarmpatch.js" node$v/; done
fi
if has cl || has gcc || has cc; then
  apps+=(c); cp "$P/program.c" "$B/c/swarmpatch.h" "$dist"/*swarmpatch* .
  for v in 1 2; do
    prepare c $v
    if has cl; then
      MSYS_NO_PATHCONV=1 cl /nologo /utf-8 /DVERSION=$v program.c /Fe:program.exe swarmpatch.dll.lib /link /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup > cl.txt || { cat cl.txt; exit 1; }
    elif [ "$(uname)" = Darwin ]; then cc -DVERSION=$v program.c -L. -lswarmpatch -Wl,-rpath,@executable_path -o program
    else $(has gcc && echo gcc || echo cc) -DVERSION=$v program.c -L. -lswarmpatch -Wl,-rpath,'$ORIGIN' -o program$X
    fi
    cp program$X c$v/
  done
fi
if has dotnet; then
  # On a Mac, the program looks for .NET only in its default place.
  [ "$(uname)" != Darwin ] || export DOTNET_ROOT="${DOTNET_ROOT:-$(dirname "$(readlink -f "$(command -v dotnet)")")}"
  export TargetFramework=net$(dotnet --version | cut -d. -f1).0
  cs() { # name, dotnet command, extra options
    apps+=($1); mkdir $1; cp "$P"/{Program.cs,program.csproj} "$B/csharp/SwarmPatch.cs" $1/
    dotnet $2 $1 -c Release -o $1-out --nologo -v q ${3:-} > cs.txt || { cat cs.txt; exit 1; }
    for v in 1 2; do prepare $1 $v; cp -r $1-out/. $1$v/; done
  }
  cs csharp build
  # For users without .NET: everything is inside a single program. Downloads the runtime, so only on GitHub.
  [ -z "${CI:-}" ] || cs csharp-single publish "--use-current-runtime --self-contained -p:PublishSingleFile=true"
fi
if has pyinstaller; then
  # For users without Python: everything is inside a single program.
  apps+=(pyinstaller); mkdir pyinstaller; cp "$P/program.py" "$B/python/swarmpatch.py" "$dist/$LIBRARY" pyinstaller/
  (cd pyinstaller && pyinstaller --onefile --noconsole --log-level ERROR --add-binary "$LIBRARY:." program.py)
  for v in 1 2; do prepare pyinstaller $v; rm "pyinstaller$v/$LIBRARY"; cp "pyinstaller/dist/program$X" pyinstaller$v/; done
fi
for a in python node c csharp pyinstaller; do [[ " ${apps[*]} " == *" $a "* ]] || echo "skipped: $a"; done

publish() { for a in "${apps[@]}"; do
  "$CLI" publish $a$1 --app $a --version $1.0 --key k.secret > publish.txt || { cat publish.txt; exit 1; }
done; }
publish 1
"$CLI" serve --listen 127.0.0.1:$PORT --stun "" --interval 2 --busy-interval 1 > server.txt 2>&1 &
for _ in $(seq 50); do grep -q listening server.txt && break; sleep 0.1; done
for a in "${apps[@]}"; do
  cp -r ${a}1 user-$a
  case $a in python) run=($PY program.py);; node) run=(node program.js);; *) run=(./program$X);; esac
  (cd user-$a && "${run[@]}" $a > output.txt 2>&1) &
done
sleep 1.5; publish 2
start=$SECONDS; failed=0
expected=$'version 1 running 1 notice 1\nrestart\nversion 2 running 1 notice 0'
log() { [ ! -f "user-$1/log.txt" ] || tr -d '\r' < "user-$1/log.txt"; }
for a in "${apps[@]}"; do
  while [ "$(log $a)" != "$expected" ] && [ $((SECONDS - start)) -lt 40 ]; do sleep 0.2; done
done
sleep 1
for a in "${apps[@]}"; do
  if [ "$(log $a)" = "$expected" ] && diff -r -x .swarmpatch -x log.txt -x output.txt -x __pycache__ ${a}2 user-$a; then echo "ok: $a"
  else failed=1; echo "FAILED: $a"; cat user-$a/log.txt user-$a/output.txt; ls -la user-$a user-$a/.swarmpatch; fi
done
exit $failed
