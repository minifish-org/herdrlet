#!/bin/sh
# Run instead of local client checks when the system clipboard is needed.
set -eu
if [ "${GITHUB_ACTIONS-}" != true ] || [ "${RUNNER_ENVIRONMENT-}" != github-hosted ] ||
    [ "$(uname -sm)" != "Darwin arm64" ]; then
    echo "NOT RUN. System clipboard checks require a disposable hosted Mac." >&2
    exit 1
fi

tools=$(mktemp -d "$RUNNER_TEMP/herdrlet-tools.XXXXXXXX")
command -v tmux >/dev/null || brew install tmux
curl -fsSL --retry 3 https://releases.herdr.dev/core/0.1.23/herdr-core-macos-aarch64.tar.gz \
    -o "$tools/core.tar.gz"
printf '%s  %s\n' 42627cb9328d181b80aaa82f64e4f404fd7df12f9f8c723269d7208d5ea76d09 \
    "$tools/core.tar.gz" | shasum -a 256 -c -
tar -xzf "$tools/core.tar.gz" -C "$tools" herdr-core
ln -s herdr-core "$tools/hc"
npm install --prefix "$tools" --no-save --no-audit --no-fund --ignore-scripts --package-lock=false \
    @openai/codex@0.179.0-alpha.5 @earendil-works/pi-coding-agent@1.10.0
export PATH="$tools:$tools/node_modules/.bin:$PATH"

exec python3 -u scripts/agent-checks.py --disposable-desktop "$@"
