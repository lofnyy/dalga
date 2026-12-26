#!/usr/bin/env bash
# Publishes the version in Cargo.toml on the Releases page, under the name of whoever runs this: release.sh
# Uses the files that GitHub Actions built and tested. Before this, push the commit and start the "test" workflow
# by hand (gh workflow run test.yml); started that way, it also tests on Macs with Apple silicon.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1); commit=$(git rev-parse HEAD)
[ -z "$(git status --porcelain)" ] || { echo "ERROR: there are uncommitted changes"; exit 1; }
run=$(gh run list --workflow test.yml --event workflow_dispatch --commit "$commit" --status success --limit 1 --json databaseId --jq '.[].databaseId')
[ -n "$run" ] || { echo "ERROR: no successful test run that was started by hand for $commit"; exit 1; }
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
gh run download "$run" -n release -D "$tmp"
[ "$(cat "$tmp/version.txt")" = "$version" ] || { echo "ERROR: run $run built version $(cat "$tmp/version.txt"), not $version"; exit 1; }
(cd "$tmp/files" && sha256sum -c SHA256SUMS.txt)
gh release create "v$version" "$tmp"/files/* --target "$commit" --title "SwarmPatch $version" --notes-file "$tmp/notes.md"
