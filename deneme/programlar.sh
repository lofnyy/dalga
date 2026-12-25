#!/usr/bin/env bash
# Python, Node.js, C ve C# ile yazılmış gerçek programları açar, güncelletir ve yeni sürümle
# geri geldiklerini denetler: programlar.sh <araclar/derle.sh'nin çıktı klasörü>
# Bilgisayarda bulunmayan diller atlanır.
set -euo pipefail
kok=$(cd "$(dirname "$0")/.." && pwd); ikili=$(cd "$1" && pwd)
is=$(mktemp -d); cd "$is"
trap 'kill $(jobs -p) 2>/dev/null || true; cd /; rm -rf "$is" 2>/dev/null || true' EXIT
Y="$ikili/dalga-yayinci"; [ -f "$Y" ] || Y+=.exe
case "$(uname)" in Darwin) K=libdalga.dylib;; Linux) K=libdalga.so;; *) K=dalga.dll; X=.exe;; esac
X=${X:-}; P="$kok/deneme/programlar"; E="$kok/entegrasyon"; PORT=${PORT:-8795}
var() { command -v "$1" > /dev/null 2>&1; }
PY=python3; var pythonw && PY=python

AYAR="http://127.0.0.1:$PORT $("$Y" anahtar k.secret | grep -o '[0-9a-f]\{64\}')"
diller=()
hazirla() { # ad, sürüm: ortak dosyalar
  mkdir -p "$1$2"; echo "$AYAR" > "$1$2/ayar.txt"; echo "$2" > "$1$2/surum.txt"
  head -c 3000000 /dev/urandom > "$1$2/veri.bin"; cp "$ikili/$K" "$1$2/"
}
if var $PY; then
  diller+=(python); for v in 1 2; do hazirla python $v; cp "$P/program.py" "$E/python/dalga.py" python$v/; done
fi
if var node; then
  diller+=(node); for v in 1 2; do hazirla node $v; cp "$P/program.js" "$E/node/dalga.js" node$v/; done
fi
if var cl || var gcc || var cc; then
  diller+=(c); cp "$P/program.c" "$E/c/dalga.h" "$ikili"/*dalga* .
  for v in 1 2; do
    hazirla c $v
    if var cl; then
      MSYS_NO_PATHCONV=1 cl /nologo /utf-8 /DSURUM=$v program.c /Fe:program.exe dalga.dll.lib /link /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup > cl.txt || { cat cl.txt; exit 1; }
    elif [ "$(uname)" = Darwin ]; then cc -DSURUM=$v program.c -L. -ldalga -Wl,-rpath,@executable_path -o program
    else $(var gcc && echo gcc || echo cc) -DSURUM=$v program.c -L. -ldalga -Wl,-rpath,'$ORIGIN' -o program$X
    fi
    cp program$X c$v/
  done
fi
if var dotnet; then
  # Program .NET'i Mac'te yalnızca standart yerinde arar.
  [ "$(uname)" != Darwin ] || export DOTNET_ROOT="${DOTNET_ROOT:-$(dirname "$(readlink -f "$(command -v dotnet)")")}"
  export TargetFramework=net$(dotnet --version | cut -d. -f1).0
  cs() { # ad, dotnet komutu, ek seçenekler
    diller+=($1); mkdir $1; cp "$P"/{Program.cs,program.csproj} "$E/csharp/Dalga.cs" $1/
    dotnet $2 $1 -c Release -o $1bin --nologo -v q ${3:-} > cs.txt || { cat cs.txt; exit 1; }
    for v in 1 2; do hazirla $1 $v; cp -r $1bin/. $1$v/; done
  }
  cs cs build
  # Kullanıcıda .NET gerekmez: her şey tek bir programın içindedir. Çalışma paketini indirdiği için yalnızca GitHub'da.
  [ -z "${CI:-}" ] || cs cstek publish "--use-current-runtime --self-contained -p:PublishSingleFile=true"
fi
if var pyinstaller; then
  # Kullanıcıda Python gerekmez: her şey tek bir programın içindedir.
  diller+=(tek); mkdir tek; cp "$P/program.py" "$E/python/dalga.py" "$ikili/$K" tek/
  (cd tek && pyinstaller --onefile --noconsole --log-level ERROR --add-binary "$K:." program.py)
  for v in 1 2; do hazirla tek $v; rm "tek$v/$K"; cp "tek/dist/program$X" tek$v/; done
fi
for d in python node c cs pyinstaller; do [[ $d == pyinstaller ]] && var pyinstaller || [[ " ${diller[*]} " == *" $d "* ]] || echo "atlandı: $d"; done

yayinla() { for d in "${diller[@]}"; do
  c=(); case $d in c|cs|cstek|tek) c=(--calistirilabilir program$X);; esac
  "$Y" yayinla $d$1 --uygulama $d --surum $1.0 --anahtar k.secret ${c[@]+"${c[@]}"} > yayin.txt || { cat yayin.txt; exit 1; }
done; }
yayinla 1
"$Y" sunucu --dinle 127.0.0.1:$PORT --stun "" --yoklama 2 --indirirken-yoklama 1 > sunucu.txt 2>&1 &
for _ in $(seq 50); do grep -q dinleniyor sunucu.txt && break; sleep 0.1; done
for d in "${diller[@]}"; do
  cp -r ${d}1 k_$d
  case $d in python) k=($PY program.py);; node) k=(node program.js);; *) k=(./program$X);; esac
  (cd k_$d && "${k[@]}" $d > cikti.txt 2>&1) &
done
sleep 1.5; yayinla 2
basla=$SECONDS; hata=0
beklenen=$'surum 1 calisiyor 1 bildirim 1\nyeniden baslat\nsurum 2 calisiyor 1 bildirim 0'
gunluk() { [ ! -f "k_$1/log.txt" ] || tr -d '\r' < "k_$1/log.txt"; }
for d in "${diller[@]}"; do
  while [ "$(gunluk $d)" != "$beklenen" ] && [ $((SECONDS - basla)) -lt 40 ]; do sleep 0.2; done
done
sleep 1
for d in "${diller[@]}"; do
  if [ "$(gunluk $d)" = "$beklenen" ] && diff -r -x .dalga -x log.txt -x cikti.txt -x __pycache__ ${d}2 k_$d; then echo "tamam: $d"
  else hata=1; echo "HATA: $d"; cat k_$d/log.txt k_$d/cikti.txt; ls -la k_$d k_$d/.dalga; fi
done
exit $hata
