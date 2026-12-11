#!/bin/sh
set -eu

usage() {
    printf '%s\n' 'Usage: sh scripts/tui-formula.sh ARCHIVE GITHUB_RELEASE_ASSET_URL' >&2
    exit 2
}

[ "$#" -eq 2 ] || usage
archive=$1
url=$2
[ -f "$archive" ] || usage
case "$url" in
    *[!A-Za-z0-9:./_+-]*) usage ;;
esac

version=$(printf '%s\n' "$url" | sed -nE \
    's|^https://github\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/releases/download/v([0-9]+\.[0-9]+\.[0-9]+[-+.A-Za-z0-9]*)/[^/]+$|\1|p')
[ -n "$version" ] || usage
asset="herdrlet-tui-v$version-macos-arm64.tar.gz"
[ "${url##*/}" = "$asset" ] && [ "${archive##*/}" = "$asset" ] || usage
checksum=$(shasum -a 256 < "$archive")

cat <<EOF
class HerdrletTui < Formula
  desc "Terminal UI client for Herdr Core"
  homepage "${url%/releases/download/*}"
  url "$url"
  version "$version"
  sha256 "${checksum%% *}"
  license "Apache-2.0"

  depends_on arch: :arm64
  depends_on macos: :sonoma

  def install
    bin.install "herdrlet-tui"
    pkgshare.install "LICENSE.txt", "THIRD-PARTY-NOTICES.txt"
  end

  test do
    system "#{bin}/herdrlet-tui", "--help"
  end
end
EOF
