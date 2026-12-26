#!/usr/bin/env bash
# The server's side of the test over the real internet; started by .github/workflows/internet.yml.
set -euo pipefail
CLI=dist-Linux/swarmpatch-cli
if [ "$1" = prepare ]; then
  chmod +x $CLI
  curl -fsSL -o cloudflared https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64
  chmod +x cloudflared
  KEY=$($CLI keygen k.secret | grep -o '[0-9a-f]\{64\}')
  # Only one user may download from the server, so that the others really have to download from each other.
  nohup $CLI serve --first-wave-min 1 --first-wave 0 --slow-after 60 --interval 5 --busy-interval 3 > server.log 2>&1 &
  nohup ./cloudflared tunnel --no-autoupdate --url http://127.0.0.1:8787 > tunnel.log 2>&1 &
  for _ in $(seq 60); do URL=$(grep -o 'https://[a-z0-9-]*\.trycloudflare\.com' tunnel.log | head -1 || true); [ -n "$URL" ] && break; sleep 1; done
  [ -n "$URL" ] || { cat tunnel.log; exit 1; }

  # The same folder holds the program and the library of every system.
  mkdir v1; echo "$URL $KEY" > v1/config.txt; head -c 5000000 /dev/urandom > v1/common.bin
  cp dist-Linux/libswarmpatch.so dist-Windows/swarmpatch.dll v1/
  cp dist-Linux/test_program v1/game-linux; cp dist-Windows/test_program.exe v1/game.exe
  [ ! -d dist-macOS ] || { cp dist-macOS/libswarmpatch.dylib v1/; cp dist-macOS/test_program v1/game-macos; }
  cp -r v1 v2; printf 1 > v1/version.txt; printf 2 > v2/version.txt
  head -c 40000000 /dev/urandom > v2/new.bin
  # The running program itself changes as well (except on macOS, where that would break its signature).
  printf x >> v2/game-linux; printf x >> v2/game.exe
  $CLI publish v1 --app game --version 1.0 --key k.secret
  mkdir install; cp -r v1 install/game; (cd v2 && sha256sum -- *) > install/v2.sha256
else
  status() { $CLI status game; }
  for _ in $(seq 200); do status | grep -q " $USERS online" && break; sleep 3; done
  status
  $CLI publish v2 --app game --version 2.0 --key k.secret
  start=$SECONDS
  for _ in $(seq 300); do status | grep -q "release 2: $USERS of $USERS " && break; sleep 1; done
  echo "time until everyone had it: $((SECONDS - start)) s"
  # The server keeps answering until the users have opened the new version and left.
  sleep 150; status; cat server.log
  status | grep -q "release 2: $USERS of $USERS "
fi
