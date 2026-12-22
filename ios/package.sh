#!/bin/sh
set -eu

usage() {
    printf '%s\n' 'Usage: sh ios/package.sh simulator | device IDENTITY PROFILE | store IDENTITY PROFILE NOTICES_FILE' >&2
    exit 2
}

notices=
build_number=${HERDRLET_IOS_BUILD_NUMBER:-1}
case "${1-}" in
    simulator)
        [ "$#" -eq 1 ] || usage
        sdk=iphonesimulator
        platform=iPhoneSimulator
        target=aarch64-apple-ios-sim
        ;;
    device|store)
        if [ "$1" = store ]; then
            [ "$#" -eq 4 ] || usage
            if [ ! -f "$4" ] || [ ! -s "$4" ] || [ ! -r "$4" ]; then
                printf '%s\n' 'Use a readable, nonempty iOS third-party notices file.' >&2
                exit 2
            fi
            notices="$(cd "$(dirname "$4")" && pwd)/$(basename "$4")"
        else
            [ "$#" -eq 3 ] || usage
        fi
        sdk=iphoneos
        platform=iPhoneOS
        target=aarch64-apple-ios
        identity=$2
        profile="$(cd "$(dirname "$3")" && pwd)/$(basename "$3")"
        [ -f "$profile" ] || usage
        if [ "$1" = store ]; then
            case "$identity" in
                'Apple Distribution: '*) ;;
                *) printf '%s\n' 'Store packaging requires an Apple Distribution identity.' >&2; exit 2 ;;
            esac
        fi
        ;;
    *) usage ;;
esac

cd "$(dirname "$0")/.."
if [ "$1" = store ]; then
    sh scripts/check-release.sh >&2
fi
. ./scripts/package-build-paths.sh
sdk_root=$(xcrun --sdk "$sdk" --show-sdk-path)
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
minimum=$(plutil -extract MinimumOSVersion raw ios/Info.plist)
bundle_id=$(plutil -extract CFBundleIdentifier raw ios/Info.plist)
mkdir -p target
stage=$(mktemp -d "$(pwd)/target/ios-${1}.XXXXXX")

if [ "$1" != simulator ]; then
    decoded="$stage/profile.plist"
    security cms -D -i "$profile" -o "$decoded"
    prefix=$(plutil -extract ApplicationIdentifierPrefix.0 raw "$decoded")
    team=$(plutil -extract TeamIdentifier.0 raw "$decoded")
    app_id="$prefix.$bundle_id"
    allowed_app=$(plutil -extract Entitlements.application-identifier raw "$decoded")
    debug=$(plutil -extract Entitlements.get-task-allow raw "$decoded" 2>/dev/null || true)
    if [ "$allowed_app" != "$app_id" ] && [ "$allowed_app" != "$prefix.*" ]; then
        printf 'The provisioning profile does not cover %s\n' "$bundle_id" >&2
        exit 1
    fi
    entitlements="$stage/entitlements.plist"
    plutil -create xml1 "$entitlements"
    plutil -insert application-identifier -string "$app_id" "$entitlements"
    plutil -insert 'com\.apple\.developer\.team-identifier' -string "$team" "$entitlements"
    plutil -insert keychain-access-groups -json "[\"$app_id\"]" "$entitlements"
    if [ "$1" = store ]; then
        beta=$(plutil -extract Entitlements.beta-reports-active raw "$decoded" 2>/dev/null || true)
        if [ "$allowed_app" != "$app_id" ] || [ "$beta" != true ] || [ "$debug" = true ]; then
            printf 'Use an explicit App Store Connect profile for %s.\n' "$bundle_id" >&2
            exit 1
        fi
        plutil -insert beta-reports-active -bool true "$entitlements"
    elif [ "$debug" = true ]; then
        plutil -insert get-task-allow -bool true "$entitlements"
    fi
fi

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
if [ "$1" = store ]; then
    app="$stage/Payload/herdrlet.app"
fi
mkdir -p "$app"
cp "target/$target/release/herdrlet" "$app/herdrlet"
prepare_packaged_binary "$app/herdrlet"
cp ios/Info.plist "$app/Info.plist"
install -m 644 ios/PrivacyInfo.xcprivacy "$app/PrivacyInfo.xcprivacy"
install -m 644 LICENSE "$app/LICENSE.txt"
install -m 644 assets/fonts/OFL.txt "$app/JetBrainsMono-OFL.txt"
if [ -n "$notices" ]; then
    install -m 644 "$notices" "$app/THIRD-PARTY-NOTICES.txt"
fi
plutil -insert CFBundleShortVersionString -string "$version" "$app/Info.plist"
plutil -insert CFBundleVersion -string "$build_number" "$app/Info.plist"
plutil -insert CFBundleSupportedPlatforms -json "[\"$platform\"]" "$app/Info.plist"

if [ "$1" = store ]; then
    # Xcode normally adds these fields while processing the app's Info.plist.
    info="$app/Info.plist"
    sdk_platform=$(xcrun --sdk "$sdk" --show-sdk-platform-path)
    platform_version=$(xcrun --sdk "$sdk" --show-sdk-platform-version)
    platform_build=$(plutil -extract ProductBuildVersion raw "$sdk_platform/version.plist")
    sdk_name=$(plutil -extract CanonicalName raw "$sdk_root/SDKSettings.plist")
    sdk_build=$(xcrun --sdk "$sdk" --show-sdk-build-version)
    machine_build=$(sw_vers -buildVersion)
    xcode_details=$(xcodebuild -version)
    xcode_actual=$(printf '%s\n' "$xcode_details" | awk '/^Xcode / { split($2, v, "."); printf "%d%d%d", v[1], v[2], v[3]; exit }')
    xcode_build=$(printf '%s\n' "$xcode_details" | awk '/^Build version / { print $3; exit }')
    if [ -z "$xcode_actual" ] || [ -z "$xcode_build" ]; then
        printf '%s\n' 'Could not determine the selected Xcode version and build.' >&2
        exit 1
    fi
    plutil -insert BuildMachineOSBuild -string "$machine_build" "$info"
    plutil -insert DTCompiler -string com.apple.compilers.llvm.clang.1_0 "$info"
    plutil -insert DTPlatformName -string "$sdk" "$info"
    plutil -insert DTPlatformVersion -string "$platform_version" "$info"
    plutil -insert DTPlatformBuild -string "$platform_build" "$info"
    plutil -insert DTSDKName -string "$sdk_name" "$info"
    plutil -insert DTSDKBuild -string "$sdk_build" "$info"
    plutil -insert DTXcode -string "$xcode_actual" "$info"
    plutil -insert DTXcodeBuild -string "$xcode_build" "$info"
fi

catalog="$stage/Assets.xcassets"
iconset="$catalog/AppIcon.appiconset"
mkdir -p "$iconset"
# Composite the source over a background before compiling the iOS icon catalog.
xcrun --sdk macosx swift ios/flatten-app-icon.swift assets/herdrlet-icon.png "$iconset/AppIcon.png" >&2
cat > "$iconset/Contents.json" <<'EOF'
{
  "images": [{"filename": "AppIcon.png", "idiom": "universal", "platform": "ios", "size": "1024x1024"}],
  "info": {"author": "xcode", "version": 1}
}
EOF
icon_info="$stage/AppIcon-Info.plist"
xcrun --sdk "$sdk" actool "$catalog" --compile "$app" \
    --platform "$sdk" --minimum-deployment-target "$minimum" \
    --target-device iphone --target-device ipad --app-icon AppIcon \
    --output-partial-info-plist "$icon_info" --output-format human-readable-text \
    --errors --warnings >&2
/usr/libexec/PlistBuddy -c "Merge \"$icon_info\"" "$app/Info.plist" >&2

if [ "$1" != simulator ]; then
    cp "$profile" "$app/embedded.mobileprovision"
    plutil -insert UIRequiredDeviceCapabilities -json '["arm64"]' "$app/Info.plist"
    codesign --force --sign "$identity" --timestamp=none --entitlements "$entitlements" "$app"
else
    codesign --force --sign - "$app"
fi
if [ "$1" = store ]; then
    ipa="$stage/herdrlet.ipa"
    ditto -c -k --norsrc --keepParent "$stage/Payload" "$ipa"
    ditto -x -k "$ipa" "$stage/extracted"
    app="$stage/extracted/Payload/herdrlet.app"
fi
codesign --verify --strict "$app"
if [ "$1" = store ]; then
    test "$(plutil -extract CFBundleVersion raw "$app/Info.plist")" = "$build_number"
    uuid=$(dwarfdump --uuid "target/$target/release/herdrlet" | awk '{print $2}')
    test -n "$uuid"
    test "$(dwarfdump --uuid "$app/herdrlet" | awk '{print $2}')" = "$uuid"
    cmp LICENSE "$app/LICENSE.txt"
    cmp "$notices" "$app/THIRD-PARTY-NOTICES.txt"
    cmp assets/fonts/OFL.txt "$app/JetBrainsMono-OFL.txt"
    plutil -extract DeveloperCertificates.0 raw "$decoded" | base64 -D > "$stage/profile.der"
    codesign --display --extract-certificates="$stage/signer" "$app" >&2
    if ! cmp -s "$stage/profile.der" "$stage/signer0"; then
        printf '%s\n' 'The signing identity does not match the profile certificate.' >&2
        exit 1
    fi
    rm -rf "$stage/extracted"
    shasum -a 256 "$ipa" >&2
    printf '%s\n' "$ipa"
else
    printf '%s\n' "$app"
fi
