# Releasing herdrlet

The binary release targets are the Apple Silicon macOS GUI and TUI and the universal iPhone and iPad app. Linux users can [build the desktop or TUI from source](../README.md#build-and-run).

Release only the requested platforms. Use a new version and tag. Keep v0.1.0 and v0.1.1 as private drafts because those binaries contain absolute build paths.

Test affected behavior during development. Package the tested commit once. The distribution scripts run `sh scripts/check-release.sh` locally to check the working tree and locked binding. No hosted CI run, fresh clone or separate validation branch is required.

## Configured release Mac

From the checkout on the configured Mac, use the existing file-based Keychain even when the screen is locked. Run `herdrlet-release check`, then `herdrlet-release package BUILD_NUMBER NOTICES_FILE`. Use `herdrlet-release run COMMAND [ARGS...]` for the updater manifest and publication. Skip the manual signing setup and packaging command below.

## Set up Apple signing

Sign in to the developer team in Xcode Settings under Accounts. In Manage Certificates, create or import a **Developer ID Application** identity for macOS downloads and an **Apple Distribution** identity for App Store Connect. Use `security find-identity -v -p codesigning` to verify both identities have their private keys available on the build Mac. [Xcode signing identities](https://developer.apple.com/documentation/Xcode/sharing-your-teams-signing-certificates)

Save notarization credentials in a Keychain profile. The interactive command prompts for authentication.

```sh
xcrun notarytool store-credentials herdrlet-notary
```

For iPhone and iPad, register the explicit App ID `org.minifish.herdrlet`, create its App Store Connect record with the name **Herdrlet**, and create an App Store Connect provisioning profile for the Apple Distribution certificate. [App Store Connect provisioning](https://developer.apple.com/help/account/provisioning-profiles/create-an-app-store-provisioning-profile/)

## macOS

Build the Apple Silicon App ZIP and TUI tarball with `sh scripts/package-macos.sh --local` for local testing. For distribution, use a new Cargo version and tag, a valid Developer ID Application identity, a `notarytool` Keychain profile, a build number greater than the previous release's, dependency notices, and the updater's public key. The App archive includes its stapled ticket. Gatekeeper can look up the standalone TUI's notarization ticket online. [Apple notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)

Prepare `THIRD-PARTY-NOTICES.txt` using the locked dependency trees for both macOS builds. Include the license texts and notices for the bundled libghostty-vt and its native dependencies.

```sh
cargo tree --locked --target aarch64-apple-darwin --no-default-features --features desktop -e normal
cargo tree --locked --target aarch64-apple-darwin --no-default-features --features tui -e normal
```

Use the [NSH CLI](https://nsh.dev/docs/installation/) to generate the updater key pair once. Reuse the same key pair for later updates.

```sh
nsh keygen /secure/path/herdrlet-update  # Once, outside the repository
package_dir=$(HERDRLET_UPDATE_PUBLIC_KEY_FILE=/secure/path/herdrlet-update.pub \
  sh scripts/package-macos.sh --release 'Developer ID Application: Your Name (TEAMID)' \
  herdrlet-notary 3 THIRD-PARTY-NOTICES.txt)
cargo run --locked --example macos-update-manifest -- \
  "$package_dir"/herdrlet-v*-macos-arm64.zip /secure/path/herdrlet-update.secret
```

Keep the private key in release signing storage. The app trusts the corresponding bundled public key. For an anonymously accessible GitHub release, publish the App ZIP, TUI tarball, `SHA256SUMS`, `latest.json`, and `latest.json.sig` together. The manifest example signs the App ZIP's version-specific GitHub URL. To host the feed elsewhere, set `HERDRLET_UPDATE_FEED_URL` during packaging and use a manifest signed for an anonymously accessible ZIP URL. [NSH app updates](https://nsh.dev/docs/app-updates/)

Check the two archives against `SHA256SUMS`, extract them and run `codesign --verify --strict` on both executables. Confirm notarization and bundled licenses. Smoke-test the packaged clients if packaging changed. Publish those same five files, then verify the public downloads and update feed.

### Homebrew

Generate both casks for [minifish-org/homebrew-tap](https://github.com/minifish-org/homebrew-tap) with `package_dir` set to the directory containing the verified downloads. The archive versions must match `Cargo.toml`. The desktop cask installs the app bundle. The TUI cask links the signed executable with Homebrew's [`binary` stanza](https://docs.brew.sh/Cask-Cookbook#stanza-binary).

```sh
set -eu
tap_dir=../homebrew-tap
sh scripts/homebrew-cask.sh "$package_dir"/herdrlet-v*-macos-arm64.zip > "$package_dir/herdrlet.rb"
sh scripts/homebrew-cask.sh "$package_dir"/herdrlet-tui-v*-macos-arm64.tar.gz > "$package_dir/herdrlet-tui.rb"
cp "$package_dir/herdrlet.rb" "$package_dir/herdrlet-tui.rb" "$tap_dir/Casks/"
git -C "$tap_dir" diff -- Casks/herdrlet.rb Casks/herdrlet-tui.rb
```

Review the versions and SHA-256 hashes, then commit and push both files to the tap. On a clean Mac, verify installation from the public tap and repeat the disposable session checks with the installed clients.

```sh
brew install --cask minifish-org/tap/herdrlet
brew install --cask minifish-org/tap/herdrlet-tui
brew readall minifish-org/tap
```

## iPhone and iPad

Prepare `THIRD-PARTY-NOTICES-ios.txt` using the locked iOS dependency tree and the license and notices for the bundled libghostty-vt. The packager embeds the project's license and this notice file before signing.

```sh
cargo tree --locked --target aarch64-apple-ios --no-default-features --features mobile -e normal
```

```sh
set -eu
build=1 # Set the next unused number before packaging.
ipa=$(HERDRLET_IOS_BUILD_NUMBER="$build" sh ios/package.sh store \
  'Apple Distribution: Your Name (TEAMID)' app-store.mobileprovision \
  THIRD-PARTY-NOTICES-ios.txt)
check=$(mktemp -d)
ditto -x -k "$ipa" "$check"
app="$check/Payload/herdrlet.app"
codesign --verify --strict "$app"
test "$(plutil -extract CFBundleVersion raw "$app/Info.plist")" = "$build"
uuid=$(dwarfdump --uuid target/aarch64-apple-ios/release/herdrlet | awk '{print $2}')
test -n "$uuid"
test "$(dwarfdump --uuid "$app/herdrlet" | awk '{print $2}')" = "$uuid"
shasum -a 256 "$ipa"
```

Each run creates a new directory. Upload the exact IPA printed by `shasum` to the matching App Store Connect record. Increment the build number for each upload. [Upload builds](https://developer.apple.com/help/app-store-connect/manage-builds/upload-builds)

Check the build number in TestFlight on iPhone and iPad. Install the app, inspect the Home Screen icon and connect over SSH to a disposable shell. On the software keyboard, type `ls` and tap Backspace twice. Verify the line goes through `l` to empty. Repeat after recalling a command with the up arrow. Long-press terminal output, drag both handles across a line break and use the system menu to copy the selection. Check the pasted text, including wide characters and the line break.

For App Review, provide a reachable disposable Herdr Core host and instructions that let the reviewer authorize their device's SSH key. [App Review guidelines](https://developer.apple.com/app-store/review/guidelines/)

Set the App Store Connect privacy policy URL to the published [privacy policy](privacy.md). Check that the same policy opens from the app. Review the app's privacy declarations and its SSH encryption export information in App Store Connect. [App privacy](https://developer.apple.com/help/app-store-connect/manage-app-information/manage-app-privacy/) · [Export compliance](https://developer.apple.com/help/app-store-connect/manage-app-information/overview-of-export-compliance/)
