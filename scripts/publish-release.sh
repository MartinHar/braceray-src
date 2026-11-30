#!/usr/bin/env bash
# Copies a finished release from the private code repository to the public download
# repository and publishes it there (ADR 042). Run it after the Release workflow of the tag
# is green. Needs `gh` logged in with access to both repositories.
# Usage: scripts/publish-release.sh v0.3.0
set -euo pipefail

TAG="${1:?usage: scripts/publish-release.sh v<version>}"
PRIVATE="MartinHar/braceray-src"
PUBLIC="MartinHar/braceray"

dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT

gh release download "$TAG" -R "$PRIVATE" -D "$dir"
(cd "$dir" && shasum -a 256 -c SHA256SUMS.txt)
gh release view "$TAG" -R "$PRIVATE" --json body -q .body > "$dir/notes.md"

flag="--latest"
case "$TAG" in *-*) flag="--prerelease" ;; esac

# The public repository has no source code: the tag points at its own main branch.
gh release create "$TAG" -R "$PUBLIC" \
  --title "Braceray ${TAG#v}" \
  --notes-file "$dir/notes.md" \
  --target main \
  "$flag" \
  "$dir"/Braceray-* "$dir/SHA256SUMS.txt"

echo "Published: https://github.com/$PUBLIC/releases/tag/$TAG"
