#!/usr/bin/env bash
# İnternet denemesinin sunucu tarafı (GitHub Actions'ta çalışır).
set -euo pipefail
OYUNCU=5
chmod +x bin/*
if [ "$1" = hazirla ]; then
  curl -fsSL -o cloudflared https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64
  chmod +x cloudflared
  PK=$(./bin/dalga-server keygen k.secret | grep -o '[0-9a-f]\{64\}')
  nohup ./bin/dalga-server run --min-seeds 1 --seed-percent 0 --stall-secs 600 --heartbeat-secs 5 --busy-secs 3 > sunucu.log 2>&1 &
  nohup ./cloudflared tunnel --no-autoupdate --url http://127.0.0.1:8787 > tunel.log 2>&1 &
  for _ in $(seq 60); do URL=$(grep -o 'https://[a-z0-9-]*\.trycloudflare\.com' tunel.log | head -1 || true); [ -n "$URL" ] && break; sleep 1; done
  [ -n "$URL" ] || { cat tunel.log; exit 1; }
  for v in 1 2; do
    mkdir -p "b$v"
    echo "{\"app\":\"deneme\",\"server\":\"$URL\",\"public_key\":\"$PK\",\"upload_kib\":0}" > "b$v/dalga.json"
    echo "surum $v" > "b$v/surum.txt"
  done
  head -c 5000000 /dev/urandom > b1/ortak.bin; cp b1/ortak.bin b2/
  head -c 40000000 /dev/urandom > b2/yeni.bin
  ./bin/dalga-server publish b1 --app deneme --version 1.0 --key k.secret
  mkdir -p kurulum; cp -r b1 kurulum/oyun
  (cd b2 && sha256sum *) > kurulum/v2.sha256
else
  say() { ./bin/dalga-server stats deneme; }
  for _ in $(seq 100); do say | grep -q "$OYUNCU çevrimiçi" && break; sleep 3; done
  say
  ./bin/dalga-server publish b2 --app deneme --version 2.0 --key k.secret
  basla=$(date +%s)
  for _ in $(seq 160); do sleep 3; say | grep -q "sıra 2: $OYUNCU/$OYUNCU" && break; done
  echo "süre: $(( $(date +%s) - basla )) sn"
  say; cat sunucu.log
  say | grep -q "sıra 2: $OYUNCU/$OYUNCU"
  # Oyuncular ayrılırken sunucu hâlâ yanıt versin.
  sleep 15
fi
