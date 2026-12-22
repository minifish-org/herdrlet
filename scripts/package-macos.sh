#!/bin/sh
set -eu

usage() {
    cat >&2 <<'EOF'
Usage:
  sh scripts/package-macos.sh --local [NOTICES_FILE]
  sh scripts/package-macos.sh --release 'Developer ID Application: …' NOTARY_PROFILE BUILD_NUMBER NOTICES_FILE
EOF
    exit 2
}

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

mode=${1-}
case "$mode" in
    --local)
        [ "$#" -le 2 ] || usage
        build_number=${HERDRLET_MACOS_BUILD_NUMBER:-1}
        notices=${2-}
        ;;
    --release)
        [ "$#" -eq 5 ] && [ -n "$3" ] && [ -n "$5" ] || usage
        identity=$2
        notary_profile=$3
        build_number=$4
        notices=$5
        case "$identity" in
            'Developer ID Application: '*) ;;
            *) fail 'A Developer ID Application signing identity is required.' ;;
        esac
        identities=$(security find-identity -v -p codesigning)
        case "$identities" in
            *"\"$identity\""*) ;;
            *) fail 'The specified Developer ID Application identity is unavailable.' ;;
        esac
        ;;
    *) usage ;;
esac

case "$build_number" in
    ''|0*|*[!0-9]*) fail 'Use a positive integer for the build number.' ;;
esac
if [ -n "$notices" ]; then
    [ -f "$notices" ] && [ -s "$notices" ] || fail 'The notices file must be a nonempty file.'
    notices="$(cd "$(dirname "$notices")" && pwd)/$(basename "$notices")"
fi

update_key_file=${HERDRLET_UPDATE_PUBLIC_KEY_FILE:-}
update_feed=${HERDRLET_UPDATE_FEED_URL:-}
update_key=
if [ -n "$update_key_file" ]; then
    [ -f "$update_key_file" ] || fail 'The update public key file is unavailable.'
    update_key=$(cat < "$update_key_file")
    printf '%s\n' "$update_key" | grep -Eq '^[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=$' \
        || fail 'The update public key must be one base64-encoded 32-byte Ed25519 public key.'
    case "$update_key" in
        *[!A-Za-z0-9+/=]*) fail 'The update public key must be on one line.' ;;
    esac
elif [ "$mode" = --release ] || [ -n "$update_feed" ]; then
    fail 'Set HERDRLET_UPDATE_PUBLIC_KEY_FILE to package the updater.'
fi
if [ -n "$update_feed" ]; then
    case "$update_feed" in
        *[[:space:][:cntrl:]]*) fail 'The update feed URL must not contain whitespace.' ;;
    esac
    if ! printf '%s\n' "$update_feed" | grep -Eq '^https://([^/:?#@]+|\[[0-9a-fA-F:.]+\])(:[0-9]+)?/[^?#]+$'; then
        [ "$mode" = --local ] && printf '%s\n' "$update_feed" | grep -Eq '^http://(127\.0\.0\.1|localhost|\[::1\])(:[0-9]+)?/[^?#]+$' \
            || fail 'Use an HTTPS update feed URL, or an HTTP loopback URL for local tests.'
    fi
fi

cd "$(dirname "$0")/.."
if [ "$mode" = --release ]; then
    sh scripts/check-release.sh >&2
fi
. ./scripts/package-build-paths.sh
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail 'Expected a three-part version in Cargo.toml.'

export MACOSX_DEPLOYMENT_TARGET=14.0
SDKROOT=$(xcrun --sdk macosx --show-sdk-path)
export SDKROOT
target=aarch64-apple-darwin
mkdir -p target
stage=$(mktemp -d "$(pwd)/target/macos-${mode#--}.XXXXXX")
app_name=Herdrlet
app="$stage/$app_name.app"
tui_name=herdrlet-tui-macos-arm64
tui="$stage/$tui_name"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$tui"

build() {
    # Stage each client before the next build replaces Cargo's output.
    # Both builds can reuse the same compiled dependencies.
    target_dir=target/macos
    # Rust 1.97 stripping leaves proc-macro dylibs that macOS 27 cannot load.
    CARGO_PROFILE_RELEASE_STRIP=none \
        cargo build --locked --release --target "$target" --target-dir "$target_dir" \
        --no-default-features --features "$1" >&2
    install -m 755 "$target_dir/$target/release/herdrlet" "$2"
    prepare_packaged_binary "$2"
}

build desktop "$app/Contents/MacOS/herdrlet"
build tui "$tui/herdrlet-tui"
install -m 644 assets/herdrlet-icon.icns "$app/Contents/Resources/herdrlet-icon.icns"
install -m 644 assets/fonts/OFL.txt "$app/Contents/Resources/JetBrainsMono-OFL.txt"
install -m 644 assets/sounds/Complete.wav assets/sounds/Needs-Input.wav "$app/Contents/Resources/"
for resources in "$app/Contents/Resources" "$tui"; do
    install -m 644 LICENSE "$resources/LICENSE.txt"
    if [ -n "$notices" ]; then
        install -m 644 "$notices" "$resources/THIRD-PARTY-NOTICES.txt"
    fi
done

if [ -n "$update_key" ]; then
    updater="$app/Contents/Resources/nsh"
    mkdir -p "$updater/assets"
    printf '{"id":"org.minifish.herdrlet","version":"%s"}\n' "$version" > "$updater/app.json"
    updater_config="$stage/nsh-updater.plist"
    plutil -create xml1 "$updater_config"
    plutil -insert id -string org.minifish.herdrlet "$updater_config"
    plutil -insert name -string "$app_name" "$updater_config"
    plutil -insert version -string "$version" "$updater_config"
    plutil -insert publicKey -string "$update_key" "$updater_config"
    if [ -n "$update_feed" ]; then
        plutil -insert url -string "$update_feed" "$updater_config"
    else
        plutil -insert github -string minifish-org/herdrlet "$updater_config"
    fi
    plutil -convert json -o "$updater/assets/nsh-updater.json" "$updater_config"
fi

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleDisplayName</key><string>$app_name</string>
    <key>CFBundleExecutable</key><string>herdrlet</string>
    <key>CFBundleIconFile</key><string>herdrlet-icon.icns</string>
    <key>CFBundleIdentifier</key><string>org.minifish.herdrlet</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>$app_name</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$build_number</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist" >&2

sign() {
    if [ "$mode" = --release ]; then
        codesign --force --timestamp --options runtime --sign "$identity" "$@"
    else
        codesign --force --timestamp=none --sign - "$@"
    fi
}

sign "$app"
sign --identifier org.minifish.herdrlet.tui "$tui/herdrlet-tui"

if [ "$mode" = --release ]; then
    notarize() {
        archive="$stage/notarization/$1.zip"
        response="$stage/notarization/$1.plist"
        log="$stage/notarization/$1.json"
        ditto -c -k --keepParent "$2" "$archive"
        printf 'Submitting %s for notarization.\n' "$1" >&2
        xcrun notarytool submit "$archive" --keychain-profile "$notary_profile" \
            --wait --output-format plist > "$response" || fail "Notarization failed. See $response"
        submission=$(plutil -extract id raw "$response")
        status=$(plutil -extract status raw "$response")
        xcrun notarytool log "$submission" "$log" --keychain-profile "$notary_profile" >&2
        [ "$status" = Accepted ] || fail "Notarization returned $status. See $log"
    }

    mkdir "$stage/notarization"
    notarize app "$app"
    # Apple issues a ticket for standalone executables to be looked up online.
    notarize tui "$tui"
    xcrun stapler staple "$app" >&2
else
    printf '%s\n' 'Local test packages use ad-hoc signatures.' >&2
fi

app_asset="herdrlet-v$version-macos-arm64.zip"
tui_asset="herdrlet-tui-v$version-macos-arm64.tar.gz"
# The updater extracts the ZIP directly and expects only the signed app.
ditto -c -k --norsrc --keepParent "$app" "$stage/$app_asset"
COPYFILE_DISABLE=1 tar -czf "$stage/$tui_asset" -C "$stage" "$tui_name"

# Verify the bytes users receive, including the stapled app ticket.
check="$stage/extracted"
ditto -x -k "$stage/$app_asset" "$check"
tar -xzf "$stage/$tui_asset" -C "$check"
codesign --verify --strict "$check/$app_name.app" "$check/$tui_name/herdrlet-tui"
if [ "$mode" = --release ]; then
    xcrun stapler validate "$check/$app_name.app" >&2
fi
for resources in "$check/$app_name.app/Contents/Resources" "$check/$tui_name"; do
    cmp LICENSE "$resources/LICENSE.txt"
    if [ -n "$notices" ]; then
        cmp "$notices" "$resources/THIRD-PARTY-NOTICES.txt"
    fi
done
cmp assets/fonts/OFL.txt "$check/$app_name.app/Contents/Resources/JetBrainsMono-OFL.txt"
rm -rf "$check"
(cd "$stage" && shasum -a 256 "$app_asset" "$tui_asset" > SHA256SUMS)
printf '%s\n' "$stage"
