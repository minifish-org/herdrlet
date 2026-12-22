#!/bin/sh
# Both distribution packagers run this local check before signing.
set -eu
cd "$(dirname "$0")/.."
fail() {
    echo "$*" >&2
    exit 1
}
git diff --quiet HEAD -- || fail "Commit and verify the release inputs before packaging."
extra=$(git ls-files --others --exclude-standard -- build.rs .cargo src assets examples scripts ios .github/workflows)
[ -z "$extra" ] || fail "Commit or remove untracked build inputs before packaging."

binding=$(sed -n 's/^source = "git+https:\/\/github.com\/minifish-org\/nsh-ghostty?rev=\([0-9a-f]*\)#\1"$/\1/p' Cargo.lock)
[ -n "$binding" ] || fail "Expected a revision-pinned nsh-ghostty in Cargo.lock."
echo "Ready to package $(git rev-parse --short HEAD) with nsh-ghostty $binding"
