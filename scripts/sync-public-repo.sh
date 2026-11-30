#!/usr/bin/env bash
# Updates the public download repository (README, LICENSE, SECURITY.md, issue templates,
# images, third-party licenses) from packaging/public-repo and the code repo (ADR 042).
# Usage: scripts/sync-public-repo.sh ["commit message"]
set -euo pipefail

PUBLIC="MartinHar/braceray"
root="$(cd "$(dirname "$0")/.." && pwd)"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT

git clone -q "https://github.com/$PUBLIC.git" "$dir/repo"
rsync -a --delete --exclude .git "$root/packaging/public-repo/" "$dir/repo/"
cp "$root/LICENSE" "$root/THIRD_PARTY_LICENSES.md" "$dir/repo/"
cd "$dir/repo"
git add -A
if git diff --cached --quiet; then
  echo "Public repo is up to date."
  exit 0
fi
git commit -q -m "${1:-docs: update downloads page}"
git push -q
echo "Pushed: https://github.com/$PUBLIC"
