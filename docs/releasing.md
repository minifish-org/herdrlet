# Releasing herdrlet

## First public source release

1. Push the exact `nsh-ghostty` revision pinned in `Cargo.toml` to the public fork and verify it can be fetched anonymously.
2. From a fresh clone, run the [build and test checks](integration.md#checks). Verify both macOS and Linux, including the TUI build without GTK.
3. Review everything that becomes public with the repository. The existing v0.1.0 and v0.1.1 macOS binaries contain absolute build paths. Keep their assets private or replace them before opening the repository. Review Git author metadata and the other GitHub content that will become public.
4. Open repository visibility once the review is complete. Verify anonymous source access and the links in the README.

Public source and downloadable packages have separate release steps.

## macOS

Build the Apple Silicon App ZIP and TUI tarball with `sh scripts/package-macos.sh --local` for local testing. For distribution, use a new Cargo version and tag, a valid Developer ID Application identity, a `notarytool` Keychain profile, a build number greater than the previous release's, dependency notices, and the updater's public key. The App archive includes its stapled ticket. Gatekeeper can look up the standalone TUI's notarization ticket online. [Apple notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)

Prepare `THIRD-PARTY-NOTICES.txt` using the locked dependency trees for both macOS builds. Include the license texts and notices for the bundled libghostty-vt and its native dependencies.

```sh
cargo tree --locked --target aarch64-apple-darwin --no-default-features --features desktop -e normal
cargo tree --locked --target aarch64-apple-darwin --no-default-features --features tui -e normal
```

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

Prepare iOS-specific license texts and dependency notices before distributing an IPA. The current iOS packager does not add them to the app bundle.

For iPhone and iPad distribution, use an Apple Distribution identity and an App Store Connect provisioning profile for `org.minifish.herdrlet`. Upload the resulting IPA to the matching App Store Connect app. TestFlight and the App Store handle updates for their respective builds. [App Store Connect uploads](https://developer.apple.com/help/app-store-connect/manage-builds/upload-builds)

```sh
HERDRLET_IOS_BUILD_NUMBER=1 sh ios/package.sh store \
  'Apple Distribution: Your Name (TEAMID)' app-store.mobileprovision
```
