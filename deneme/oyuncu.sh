#!/usr/bin/env bash
# Gerçek internet denemesinde tek bir kullanıcı; .github/workflows/internet.yml çalıştırır.
set -euo pipefail
for _ in $(seq 200); do gh run download "$GITHUB_RUN_ID" -n kurulum -D . 2> /dev/null && break; sleep 3; done
cd oyun
case "$(uname)" in Linux) P=./oyun-linux;; Darwin) P=./oyun-macos;; *) P=./oyun.exe;; esac
chmod +x "$P"
# Güncelleme inince bir dakika paylaşır, kendini yeni sürümle açar, bir dakika daha açık kalır.
"$P" gunluk.txt izle 60 > cikti.txt 2>&1 &
# Günlük beş dakika boyunca değişmediyse program ölmüştür.
for _ in $(seq 500); do
  grep -q '^bitti' gunluk.txt 2> /dev/null || [ -n "$(find gunluk.txt -mmin +5 2> /dev/null)" ] && break; sleep 2
done
echo "== $AD"; cat gunluk.txt cikti.txt; ls -la
grep -q '^bitti' gunluk.txt
tr -d '\r' < ../v2.sha256 | sed 's/\*/ /' | (sha256sum -c - 2> /dev/null || shasum -a 256 -c -)
