#!/usr/bin/env bash
# İnternet denemesinde tek bir oyuncu (GitHub Actions'ta çalışır).
set -euo pipefail
chmod +x bin/*
[ -z "${AKTARMA:-}" ] || export DALGA_ONLY_RELAY=1
for _ in $(seq 90); do gh run download "$GITHUB_RUN_ID" -n kurulum -D . 2>/dev/null && break; sleep 3; done
D=bin/dalga; [ -f $D ] || D=bin/dalga.exe
$D --dir oyun share ack | cat
$D --dir oyun agent > olay.log 2>&1 &
P=$!
for _ in $(seq 300); do grep -q '"ready","version":"2.0"' olay.log && break; sleep 2; done
echo "== $AD"; grep -v '"progress"' olay.log || true
echo "SONUC $AD $(grep '"progress"' olay.log | tail -1)"
grep -q '"ready","version":"2.0"' olay.log
sleep 150   # başkalarına paylaşmayı sürdür
kill $P; wait $P || true
$D --dir oyun apply | cat
cd oyun && tr -d '\r' < ../v2.sha256 | sed 's/\*/ /' | (sha256sum -c - 2>/dev/null || shasum -a 256 -c -)
