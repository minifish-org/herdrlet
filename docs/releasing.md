# Releasing Herdrlet

Release only the requested platforms. Run [regressions](integration.md#checks) during development. Use a new version and tag for public downloads. Keep v0.1.0 and v0.1.1 as private drafts because those binaries contain absolute build paths.

Package once from the tested checkout. Both distribution scripts automatically [check](../scripts/check-release.sh) the working tree and locked binding, then verify the signed files extracted from the final archives. Skip local rehearsals, CI waits and QA branches. Resume failed uploads with the same files.

## macOS

The Apple Silicon GUI and standalone TUI share a build cache. Use a higher build number and the updater's existing key pair. Reuse the notices if the dependencies, bundled assets and licenses are unchanged. Otherwise include libghostty-vt, its native dependencies and both macOS trees from `cargo tree --locked --target aarch64-apple-darwin --no-default-features --features FEATURE -e normal` for `desktop` and `tui`.

On the configured Mac, set `build`, `notices` and `update_secret` to the build number, notices path and existing updater secret key path. The helper uses the file-based Keychain even with the screen locked.

```sh
set -eu
herdrlet-release check
package_dir=$(herdrlet-release package "$build" "$notices")
herdrlet-release run cargo run --locked --example macos-update-manifest -- \
  "$package_dir"/herdrlet-v*-macos-arm64.zip "$update_secret"
```

Use `herdrlet-release run COMMAND [ARGS...]` for publication on this Mac. On another Mac follow [manual signing](#manual-signing) instead.

### Publish

1. Check the two archives against `SHA256SUMS`. Only if packaging behavior changed, smoke-test that change on the extracted files. The app carries a stapled ticket. Gatekeeper looks up the TUI ticket online. [Apple notarization](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)
2. Publish the App ZIP, TUI tarball, `SHA256SUMS`, `latest.json` and `latest.json.sig` together for the tested commit. Keep the signing key private.
3. Fetch each file anonymously once. Use the updater's latest URL for the manifest and signature, the ZIP URL in the signed manifest, and the versioned release for the tarball and sums. Compare each download with its local file. Stop if any bytes differ.

### Homebrew

Generate the [tap](https://github.com/minifish-org/homebrew-tap) casks from the same archives. The generator checks archive names against `Cargo.toml`.

```sh
set -eu
tap_dir=../homebrew-tap
sh scripts/homebrew-cask.sh "$package_dir"/herdrlet-v*-macos-arm64.zip > "$package_dir/herdrlet.rb"
sh scripts/homebrew-cask.sh "$package_dir"/herdrlet-tui-v*-macos-arm64.tar.gz > "$package_dir/herdrlet-tui.rb"
cp "$package_dir/herdrlet.rb" "$package_dir/herdrlet-tui.rb" "$tap_dir/Casks/"
git -C "$tap_dir" diff -- Casks/herdrlet.rb Casks/herdrlet-tui.rb
```

Review the version and hashes, then commit and push both casks to the tap. Confirm the published casks match. Test installation or upgrade on a clean Mac only when the cask layout or installation behavior changed.

### Manual signing

For a new signing Mac, configure the [Developer ID Application identity](https://developer.apple.com/documentation/Xcode/sharing-your-teams-signing-certificates) and save a Keychain profile with `xcrun notarytool store-credentials herdrlet-notary`. Retrieve the existing updater keys from signing storage. [NSH app updates](https://nsh.dev/docs/app-updates/)

```sh
set -eu
package_dir=$(HERDRLET_UPDATE_PUBLIC_KEY_FILE="$update_public" \
  sh scripts/package-macos.sh --release "$identity" herdrlet-notary "$build" "$notices")
cargo run --locked --example macos-update-manifest -- \
  "$package_dir"/herdrlet-v*-macos-arm64.zip "$update_secret"
```

The default feed signs a versioned GitHub ZIP URL. For a custom feed, set `HERDRLET_UPDATE_FEED_URL` when packaging and sign a manifest with a publicly accessible ZIP URL. During development, use `sh scripts/package-macos.sh --local` only when testing the package itself.

## iPhone and iPad

Use one universal IPA. Configure the Apple Distribution identity and an [App Store Connect profile](https://developer.apple.com/help/account/provisioning-profiles/create-an-app-store-provisioning-profile/) for `org.minifish.herdrlet`. Use the next unused build number. Include libghostty-vt and the dependencies from `cargo tree --locked --target aarch64-apple-ios --no-default-features --features mobile -e normal` in the iOS notices.

```sh
set -eu
ipa=$(HERDRLET_IOS_BUILD_NUMBER="$build" sh ios/package.sh store \
  "$identity" "$profile" "$notices")
```

The packager checks the IPA's signature, signing certificate, build number, executable UUID and licenses. It prints the SHA-256 to stderr. [Upload](https://developer.apple.com/help/app-store-connect/manage-builds/upload-builds) that exact IPA and confirm its build number in TestFlight. Run [device checks](agent-checks.md#additional-checks-for-affected-features) during development. Check only outstanding device or distribution-specific behavior in TestFlight.

For [App Review](https://developer.apple.com/app-store/review/guidelines/), provide a reachable disposable Core host and instructions for authorizing the reviewer's SSH key. Keep the [privacy policy](privacy.md) URL, [privacy declarations](https://developer.apple.com/help/app-store-connect/manage-app-information/manage-app-privacy/) and [SSH export information](https://developer.apple.com/help/app-store-connect/manage-app-information/overview-of-export-compliance/) current.
