#!/bin/sh
set -eu

usage() {
    printf '%s\n' 'Usage: sh scripts/homebrew-cask.sh MACOS_RELEASE_ARCHIVE' >&2
    exit 2
}

[ "$#" -eq 1 ] || usage
archive=$1
[ -f "$archive" ] && [ -s "$archive" ] || usage
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$(dirname "$0")/../Cargo.toml")
printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || usage
case "${archive##*/}" in
    "herdrlet-v$version-macos-arm64.zip")
        token=herdrlet
        extension=zip
        name=Herdrlet
        description='Native desktop client for Herdr Core'
        artifact='app "Herdrlet.app"'
        ;;
    "herdrlet-tui-v$version-macos-arm64.tar.gz")
        token=herdrlet-tui
        extension=tar.gz
        name='Herdrlet TUI'
        description='Terminal client for Herdr Core'
        artifact='binary "herdrlet-tui-macos-arm64/herdrlet-tui"'
        ;;
    *) usage ;;
esac
checksum=$(shasum -a 256 < "$archive")
repo=https://github.com/minifish-org/herdrlet

cat <<EOF
cask "$token" do
  version "$version"
  sha256 "${checksum%% *}"

  url "$repo/releases/download/v#{version}/$token-v#{version}-macos-arm64.$extension"
  name "$name"
  desc "$description"
  homepage "$repo"

EOF
if [ "$token" = herdrlet ]; then
    printf '%s\n' '  auto_updates true'
fi
cat <<EOF
  depends_on arch: :arm64
  depends_on macos: :sonoma

  $artifact
end
EOF
