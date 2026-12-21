#!/bin/sh
# Refuse stale results, including a green workflow with a skipped agent step.
set -eu
cd "$(dirname "$0")/.."
fail() {
    echo "$*" >&2
    exit 1
}
git diff --quiet HEAD -- || fail "Commit and verify the release inputs before packaging."
extra=$(git ls-files --others --exclude-standard -- build.rs .cargo src assets scripts ios .github/workflows)
[ -z "$extra" ] || fail "Untracked build inputs have no CI evidence."
command -v gh >/dev/null || fail "GitHub CLI is required to verify release checks."

verify() {
    repo="minifish-org/$1"
    revision=$2
    run=$(gh run list --repo "$repo" --workflow ci.yml --commit "$revision" --event push \
        --limit 1 --json databaseId --jq '.[0].databaseId // empty')
    [ -n "$run" ] || fail "No CI run for $repo at $revision."
    verified=$(gh run view "$run" --repo "$repo" --json headSha,conclusion,jobs --jq '
        select(.conclusion == "success")
        | select(any(.jobs[].steps[]; .name == "Test shell, Codex and Pi in AppKit and the standalone TUI" and .conclusion == "success"))
        | .headSha')
    [ "$verified" = "$revision" ] || fail "Missing passing agent checks for $repo at $revision (run $run)."
    echo "PASS $repo $revision https://github.com/$repo/actions/runs/$run"
}

binding=$(sed -n 's/^source = "git+https:\/\/github.com\/minifish-org\/nsh-ghostty?rev=\([0-9a-f]*\)#\1"$/\1/p' Cargo.lock)
[ -n "$binding" ] || fail "Expected a revision-pinned nsh-ghostty in Cargo.lock."
verify herdrlet "$(git rev-parse HEAD)"
verify nsh-ghostty "$binding"
