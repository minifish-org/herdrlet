# Releasing herdrlet

The binary release targets are the Apple Silicon macOS GUI and TUI and the universal iPhone and iPad app. Linux users can [build the desktop or TUI from source](../README.md#build-and-run).

Before tagging a release, run the [build and test checks](integration.md#checks) from a fresh clone with the exact `nsh-ghostty` revision in `Cargo.toml`. Use a new version and tag for public downloads. Keep the v0.1.0 and v0.1.1 releases as private drafts because their macOS binaries contain absolute build paths.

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

Verify the downloaded archives against `SHA256SUMS`. Extract both, check the executables with `codesign --verify --strict`, check that the license and notices are included, and search the bundled files for private build paths. Open the GUI and run the TUI with a disposable Herdr Core session. When publishing the feed, also verify anonymous download of the manifest, signature, and App ZIP.

Generate the Homebrew formula from the TUI archive and its version-specific release URL. Save the output as `Formula/herdrlet-tui.rb` in the distribution tap to enable installs and upgrades. [Homebrew tap documentation](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap)

```sh
tui_archive=$(printf '%s\n' "$package_dir"/herdrlet-tui-v*-macos-arm64.tar.gz)
version_tag=v$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
sh scripts/tui-formula.sh "$tui_archive" \
  "https://github.com/minifish-org/herdrlet/releases/download/$version_tag/${tui_archive##*/}"
```

## iPhone and iPad

Prepare `THIRD-PARTY-NOTICES-ios.txt` using the locked iOS dependency tree and the license and notices for the bundled libghostty-vt. The packager embeds the project's license and this notice file before signing.

```sh
cargo tree --locked --target aarch64-apple-ios --no-default-features --features mobile -e normal
```

```sh
HERDRLET_IOS_BUILD_NUMBER=1 sh ios/package.sh store \
  'Apple Distribution: Your Name (TEAMID)' app-store.mobileprovision \
  THIRD-PARTY-NOTICES-ios.txt
```

Upload the IPA to the matching App Store Connect record. Use TestFlight to verify installation and an SSH connection on an iPhone and an iPad. Increment the build number for each upload. For App Review, provide a reachable disposable Herdr Core host and instructions that let the reviewer authorize their device's SSH key. [Upload builds](https://developer.apple.com/help/app-store-connect/manage-builds/upload-builds) · [App Review guidelines](https://developer.apple.com/app-store/review/guidelines/)

Set the App Store Connect privacy policy URL to the published [privacy policy](privacy.md). Check that the same policy opens from the app. Review the app's privacy declarations and its SSH encryption export information in App Store Connect. [App privacy](https://developer.apple.com/help/app-store-connect/manage-app-information/manage-app-privacy/) · [Export compliance](https://developer.apple.com/help/app-store-connect/manage-app-information/overview-of-export-compliance/)
