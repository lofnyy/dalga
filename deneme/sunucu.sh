#!/usr/bin/env bash
# Gerçek internet denemesinin sunucu tarafı; .github/workflows/internet.yml çalıştırır.
set -euo pipefail
Y=ikili-Linux/dalga-yayinci
if [ "$1" = hazirla ]; then
  chmod +x $Y
  curl -fsSL -o cloudflared https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64
  chmod +x cloudflared
  PK=$($Y anahtar k.secret | grep -o '[0-9a-f]\{64\}')
  # Sunucudan yalnızca bir kişi indirebilsin ki kalanlar gerçekten birbirinden indirsin.
  nohup $Y sunucu --ilk-en-az 1 --ilk-yuzde 0 --yavas-bekleme 60 --yoklama 5 --indirirken-yoklama 3 > sunucu.log 2>&1 &
  nohup ./cloudflared tunnel --no-autoupdate --url http://127.0.0.1:8787 > tunel.log 2>&1 &
  for _ in $(seq 60); do URL=$(grep -o 'https://[a-z0-9-]*\.trycloudflare\.com' tunel.log | head -1 || true); [ -n "$URL" ] && break; sleep 1; done
  [ -n "$URL" ] || { cat tunel.log; exit 1; }

  # Aynı klasörde her sistemin programı ve kütüphanesi bulunur.
  mkdir b1; echo "$URL $PK" > b1/ayar.txt; head -c 5000000 /dev/urandom > b1/ortak.bin
  cp ikili-Linux/libdalga.so ikili-Windows/dalga.dll b1/
  cp ikili-Linux/deneme_programi b1/oyun-linux; cp ikili-Windows/deneme_programi.exe b1/oyun.exe
  [ ! -d ikili-macOS ] || { cp ikili-macOS/libdalga.dylib b1/; cp ikili-macOS/deneme_programi b1/oyun-macos; }
  cp -r b1 b2; printf 1 > b1/surum.txt; printf 2 > b2/surum.txt
  head -c 40000000 /dev/urandom > b2/yeni.bin
  # Çalışan programın kendisi de değişsin (macOS'ta imzası bozulacağı için ona dokunulmaz).
  printf x >> b2/oyun-linux; printf x >> b2/oyun.exe
  $Y yayinla b1 --uygulama oyun --surum 1.0 --anahtar k.secret
  mkdir kurulum; cp -r b1 kurulum/oyun; (cd b2 && sha256sum -- *) > kurulum/v2.sha256
else
  durum() { $Y durum oyun; }
  for _ in $(seq 200); do durum | grep -q "$KISI çevrimiçi" && break; sleep 3; done
  durum
  $Y yayinla b2 --uygulama oyun --surum 2.0 --anahtar k.secret
  basla=$SECONDS
  for _ in $(seq 300); do durum | grep -q "sıra 2: $KISI/$KISI" && break; sleep 1; done
  echo "herkese ulaşma süresi: $((SECONDS - basla)) sn"
  # Kullanıcılar yeni sürümle açılıp ayrılana kadar sunucu yanıt versin.
  sleep 150; durum; cat sunucu.log
  durum | grep -q "sıra 2: $KISI/$KISI"
fi
