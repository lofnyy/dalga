#!/usr/bin/env bash
# A single user in the test over the real internet; started by .github/workflows/internet.yml.
set -euo pipefail
for _ in $(seq 200); do gh run download "$GITHUB_RUN_ID" -n install -D . 2> /dev/null && break; sleep 3; done
cd game
case "$(uname)" in Linux) P=./game-linux;; Darwin) P=./game-macos;; *) P=./game.exe;; esac
chmod +x "$P"
# Once the update has arrived, shares it for a minute, reopens as the new version and stays open for another minute.
"$P" log.txt watch 60 > output.txt 2>&1 &
# If the log hasn't changed for five minutes, the program has died.
for _ in $(seq 500); do
  grep -q '^done' log.txt 2> /dev/null || [ -n "$(find log.txt -mmin +5 2> /dev/null)" ] && break; sleep 2
done
echo "== $NAME"; cat log.txt output.txt; ls -la
grep -q '^done' log.txt
tr -d '\r' < ../v2.sha256 | sed 's/\*/ /' | (sha256sum -c - 2> /dev/null || shasum -a 256 -c -)
