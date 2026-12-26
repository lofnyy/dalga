#!/usr/bin/env bash
# A single user in the test over the real internet; started by .github/workflows/internet.yml.
set -euo pipefail
for _ in $(seq 200); do gh run download "$GITHUB_RUN_ID" -n install -D . 2> /dev/null && break; sleep 3; done
NAT=$(python3 e2e/nat.py || python e2e/nat.py)
cd game
case "$(uname)" in Linux) P=./game-linux;; Darwin) P=./game-macos;; *) P=./game.exe;; esac
chmod +x "$P"
# Once the update has arrived, shares it for a minute, reopens as the new version and stays open for another minute.
"$P" log.txt watch 60 > output.txt 2>&1 &
# If the log hasn't changed for five minutes, the program has died.
for _ in $(seq 500); do
  grep -q '^done' log.txt 2> /dev/null || [ -n "$(find log.txt -mmin +5 2> /dev/null)" ] && break; sleep 2
done
echo "== $NAME"; echo "$NAT"; cat log.txt output.txt; ls -la
grep -q '^done' log.txt
tr -d '\r' < ../v2.sha256 | sed 's/\*/ /' | (sha256sum -c - 2> /dev/null || shasum -a 256 -c -)
# After 60 seconds, the server helps whoever gets nothing from others, so the update alone doesn't prove that users can
# connect. On a network that uses a different port for every connection, they can't; everyone else must be faster.
SECS=$(awk '/"new_version":"2.0"/ && !a { a = $1 } /"state":"ready"/ && !b { b = $1 } END { print int(b - a) }' log.txt)
echo "$NAME had the update after $SECS seconds"
if [[ "$NAT" == *"same port for everyone"* ]] && [ "$SECS" -ge 50 ]; then
  echo "::error::$NAME couldn't connect to other users, although its network allows it"; exit 1
fi
