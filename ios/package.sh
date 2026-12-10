#!/bin/sh
set -eu

usage() {
    printf '%s\n' 'Usage: sh ios/package.sh simulator | device IDENTITY PROFILE' >&2
    exit 2
}

case "${1-}" in
    simulator)
        [ "$#" -eq 1 ] || usage
        sdk=iphonesimulator
        platform=iPhoneSimulator
        target=aarch64-apple-ios-sim
        ;;
    device)
        [ "$#" -eq 3 ] || usage
        sdk=iphoneos
        platform=iPhoneOS
        target=aarch64-apple-ios
        identity=$2
        profile="$(cd "$(dirname "$3")" && pwd)/$(basename "$3")"
        [ -f "$profile" ] || usage
        ;;
    *) usage ;;
esac

cd "$(dirname "$0")/.."
sdk_root=$(xcrun --sdk "$sdk" --show-sdk-path)
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
minimum=$(plutil -extract MinimumOSVersion raw ios/Info.plist)
bundle_id=$(plutil -extract CFBundleIdentifier raw ios/Info.plist)
mkdir -p target
stage=$(mktemp -d "$(pwd)/target/ios-${1}.XXXXXX")

if [ "$1" = simulator ]; then
    # Xcode embeds simulated entitlements in Mach-O so Keychain can identify the app.
    entitlements="$stage/Simulator.xcent"
    plutil -create xml1 "$entitlements"
    plutil -insert application-identifier -string "FAKETEAMID.$bundle_id" "$entitlements"
    /usr/bin/derq query -f xml -i "$entitlements" -o "$entitlements.der" --raw
    SDKROOT="$sdk_root" IPHONEOS_DEPLOYMENT_TARGET="$minimum" \
        cargo rustc --locked --release --no-default-features --features mobile \
        --target "$target" --target-dir target -- \
        -C "link-arg=-Wl,-sectcreate,__TEXT,__entitlements,$entitlements" \
        -C "link-arg=-Wl,-sectcreate,__TEXT,__ents_der,$entitlements.der"
else
    SDKROOT="$sdk_root" IPHONEOS_DEPLOYMENT_TARGET="$minimum" \
        cargo build --locked --release --no-default-features --features mobile \
        --target "$target" --target-dir target
fi

app="$stage/herdrlet.app"
mkdir "$app"
cp "target/$target/release/herdrlet" "$app/herdrlet"
cp ios/Info.plist "$app/Info.plist"
plutil -insert CFBundleShortVersionString -string "$version" "$app/Info.plist"
plutil -insert CFBundleVersion -string "${HERDRLET_IOS_BUILD_NUMBER:-1}" "$app/Info.plist"
plutil -insert CFBundleSupportedPlatforms -json "[\"$platform\"]" "$app/Info.plist"

if [ "$1" = device ]; then
    cp "$profile" "$app/embedded.mobileprovision"
    plutil -insert UIRequiredDeviceCapabilities -json '["arm64"]' "$app/Info.plist"
    decoded="$stage/profile.plist"
    security cms -D -i "$profile" -o "$decoded"
    prefix=$(plutil -extract ApplicationIdentifierPrefix.0 raw "$decoded")
    team=$(plutil -extract TeamIdentifier.0 raw "$decoded")
    app_id="$prefix.$bundle_id"
    allowed_app=$(plutil -extract Entitlements.application-identifier raw "$decoded")
    if [ "$allowed_app" != "$app_id" ] && [ "$allowed_app" != "$prefix.*" ]; then
        printf 'The provisioning profile does not cover %s\n' "$bundle_id" >&2
        exit 1
    fi
    entitlements="$stage/entitlements.plist"
    plutil -create xml1 "$entitlements"
    plutil -insert application-identifier -string "$app_id" "$entitlements"
    plutil -insert 'com\.apple\.developer\.team-identifier' -string "$team" "$entitlements"
    plutil -insert keychain-access-groups -json "[\"$app_id\"]" "$entitlements"
    if [ "$(plutil -extract Entitlements.get-task-allow raw "$decoded" 2>/dev/null || true)" = true ]; then
        plutil -insert get-task-allow -bool true "$entitlements"
    fi
    codesign --force --sign "$identity" --entitlements "$entitlements" "$app"
else
    codesign --force --sign - "$app"
fi
codesign --verify --strict "$app"
printf '%s\n' "$app"
