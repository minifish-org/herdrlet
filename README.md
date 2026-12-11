# herdrlet

A lightweight native client for Herdr Core. An independent client for macOS, Linux, and the terminal.

## Download

The Apple Silicon packages target macOS 14 and newer. Unzip the app and open `herdrlet.app`, or extract the TUI archive and run `./herdrlet-tui` in your terminal. Install Herdr Core separately on the machines where you run terminals. [GitHub Releases](https://github.com/minifish-org/herdrlet/releases/latest)

Repository members can download the latest macOS App and TUI archives with `gh`. Replace the installed app or executable with the corresponding new copy.

```sh
gh release download --repo minifish-org/herdrlet \
  --pattern 'herdrlet-v*-macos-arm64.zip' \
  --pattern 'herdrlet-tui-v*-macos-arm64.tar.gz'
```

The update-enabled macOS app checks a signed feed at startup using NSH. The updater needs an anonymously accessible feed and App ZIP. While this repository's releases are private, download updates with the authenticated `gh` command above. Once the tap and accessible archives are published, Homebrew installations of the TUI update with `brew upgrade herdrlet-tui`.

## Build and run

The build pins Rust 1.97.0. On macOS, install the Command Line Tools for Xcode and rustup. The Apple Silicon build uses the upstream prebuilt Ghostty library.

On Linux, install a C toolchain, Zig 0.17.0, and rustup. The desktop also needs GTK 4.14 or newer and `pkg-config`. On Debian 13, install `build-essential libgtk-4-dev pkg-config` and put Zig on PATH.

```sh
cargo build --locked
cargo run --locked
```

Run the TUI in an interactive terminal without GTK by selecting its Cargo feature.

```sh
cargo run --locked --no-default-features --features tui
```

You can also build both frontends with `--features tui` and select the TUI with `herdrlet --tui`.

The Mac, iPhone, and iPad apps follow system appearance while open. The TUI detects light or dark from the outer terminal at startup and uses dark when the terminal does not report its background. Restart the TUI to refresh its interface palette after changing the outer theme.

The sidebar groups terminals by the machine where they run.

- **This Mac** or **This computer** connects directly to its Core socket. Install [Herdr Core](https://github.com/herdrdev/herdr-core#install) on that machine for local terminals. If Core is installed and the connection fails, **Start hc** runs `hc server start` for the selected socket. A running instance is reused.
- **Connect over SSH** connects directly to Core on a Linux or macOS SSH host. Enter an OpenSSH alias or `user@host`. Set up key authentication and trust that host in OpenSSH first. Install Core on the execution host. The client starts `connect` through SSH without a PTY and looks for Herdr Core on PATH or in `~/.local/bin`.

Use **+** beside **Hosts** to add an SSH machine. The app remembers successful SSH addresses and opens each saved connection directly at launch. Click a terminal to switch to it. Each group shows only terminals running on that machine. SSH credentials and host trust stay in OpenSSH. herdrlet saves its connection list in `~/.config/herdrlet/hosts.json`, or under `XDG_CONFIG_HOME` when set. Existing saved hosts load automatically on upgrade and are written to the new path on the next save.

Right-click an SSH machine and choose **Forget Machine** to remove its saved connection. Terminals on that machine keep running.

Use a command-line argument to select an initial machine. Local connections honor `HC_SOCKET`, `HC_SESSION`, `XDG_RUNTIME_DIR`, and `XDG_STATE_HOME`. Supply a socket explicitly when using a custom path from the Core configuration.

```sh
cargo run --locked -- --socket /path/to/core.sock
cargo run --locked -- --ssh my-ssh-alias
```

Click **+** beside a machine’s name to start a shell in that machine’s home directory. The new-terminal shortcut uses the open terminal’s machine, or the last selected machine when the terminal pane is empty. herdrlet prefers zsh and uses the host’s usual shell if zsh is unavailable.

Choose a terminal in the sidebar. It opens ready for input, using the terminal pane’s size. Switching terminals or closing the client keeps the program running.

In the Mac GUI, drag to select terminal text, then press ⌘C. Hold Shift while dragging when the terminal program handles the mouse itself. In the Mac TUI, drag and press Ctrl+C to copy. Click inside the terminal pane to focus it before pasting with the outer terminal’s ⌘V. In both modes, programs attached over SSH can send text to the Mac clipboard using OSC 52.

In the Mac GUI, press ⌘F to search the terminal and its retained history. Use Return or ⌘G for the next match, Shift+Return or ⇧⌘G for the previous match, and Escape in the find field to close it. ⌘A selects the active screen and its scrollback. In an alternate-screen program it selects the alternate screen. Right-click for Copy, Paste, Select All, Find, and scroll actions. Hold Shift for the menu when the program captures the mouse.

| Action | macOS | Linux desktop | TUI |
| --- | --- | --- | --- |
| New terminal | ⌘N | Ctrl+Shift+N | F2 |
| Close herdrlet | ⌘Q | Close the window | F10 |

Drag the sidebar’s right edge to adjust its width on desktop. Click the sidebar icon to hide or restore the list.

At widths below 408 points the sidebar hides automatically. Click the sidebar icon to open the sidebar over the terminal, then choose a row. Widening the client restores the previous sidebar setting and width.

A terminal keeps its assigned name. Otherwise its label follows the current folder for a shell, or the running program and folder for an app such as **Codex · herdrlet**. The sidebar shows Herdr’s reported status. Working and blocked statuses pulse at different tempos, and completion and errors highlight once. Idle terminals and terminals without a report use steady markers. The sidebar follows macOS Reduce Motion.

**Reconnect** appears if the connection fails.

## iPhone and iPad

The iOS app connects directly to machines running Herdr Core over SSH. Install Core on the SSH host. The phone uses a full-screen terminal. A wide iPad window places the machine list beside it. The terminal keeps Esc, Tab, Ctrl+C, and the arrow keys at the bottom, above the software keyboard when it opens.

1. Tap **+** in **Hosts** and enter `user@host` or `user@host:port`.
2. Tap **Copy SSH Key** and add that public key to `~/.ssh/authorized_keys` for the account on the host. Each iPhone or iPad keeps its own private key in its device Keychain.
3. Tap **Connect** and compare the displayed fingerprint with the host's SSH fingerprint before trusting it. The app rejects later changes to the trusted key. The device must be able to reach the host. Allow Local Network access when iOS asks for permission to connect to a LAN address.
4. Tap a terminal to attach. When returning from the background, herdrlet reconnects to the terminal that was open. The remote process keeps running during the gap. A fresh app launch restores the saved machines.

### Build the iOS app

Use an Apple Silicon Mac with full Xcode, the iOS platform and a simulator runtime installed, and `rustup`. The build targets iOS and iPadOS 15 or later.

```sh
rustup target add aarch64-apple-ios-sim aarch64-apple-ios
app=$(sh ios/package.sh simulator)
xcrun simctl install booted "$app"
xcrun simctl launch booted org.minifish.herdrlet
```

Boot an iPhone simulator, then an iPad simulator, and run the install and launch commands for each. For a registered device, use an Apple signing identity and a development provisioning profile covering `org.minifish.herdrlet`.

```sh
app=$(sh ios/package.sh device 'Apple Development: Your Name (TEAMID)' app.mobileprovision)
xcrun devicectl device install app --device '<device identifier>' "$app"
```

Verify with a disposable terminal on an SSH host. Attach, run `echo $$`, put the app in the background, write a marker to the terminal from the host, then reopen the app. Check that the marker is visible and the PID matches. On iPhone, check typing and scrolling with the software keyboard. On iPad, check an external keyboard and resize the app between compact and wide layouts.

The embedded SSH client passed a live OpenSSH/Herdr Core 0.1.23 fixture on macOS. The test exercised host key verification, rejected authentication, real input/output, separate stderr, and reattachment to the same terminal and PID. The ARM64 device and simulator release builds passed with Xcode 27.2 and iOS SDK 27.2. The simulator app launched and rendered its initial screen on an iPhone 18 Pro and an 11-inch iPad Pro (M5) using runtime 27.2 (24B8117). A separate iPhone simulator test using the app's SSH transport confirmed that Keychain retained the device key across launches, host key verification worked, and the client authenticated over OpenSSH and negotiated Herdr Core 0.1.23. Interactive SSH onboarding and physical-device installation are **NOT RUN**.

## Signed release packages

Build the Apple Silicon App ZIP and TUI tarball with `sh scripts/package-macos.sh --local` for local testing. Distribution uses a valid Developer ID Application identity, a `notarytool` Keychain profile, a build number greater than the previous release's, notices for the dependencies in the build, and the updater's public key. The App archive includes its stapled ticket. For the standalone TUI binary, Gatekeeper can look up the notarization ticket online. [Apple notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)

```sh
nsh keygen /secure/path/herdrlet-update  # Once, outside the repository
package_dir=$(HERDRLET_UPDATE_PUBLIC_KEY_FILE=/secure/path/herdrlet-update.pub \
  sh scripts/package-macos.sh --release 'Developer ID Application: Your Name (TEAMID)' \
  herdrlet-notary 3 THIRD-PARTY-NOTICES.txt)
cargo run --locked --example macos-update-manifest -- \
  "$package_dir"/herdrlet-v*-macos-arm64.zip /secure/path/herdrlet-update.secret
```

Keep the private key in release signing storage. The app trusts the corresponding bundled public key. For an anonymously accessible GitHub release, publish the App ZIP, TUI tarball, `latest.json`, and `latest.json.sig` together. The manifest example signs the App ZIP's version-specific GitHub URL. To host the feed elsewhere, set `HERDRLET_UPDATE_FEED_URL` during packaging and use a manifest signed for an anonymously accessible ZIP URL. [NSH app updates](https://nsh.dev/docs/app-updates/)

Generate the Homebrew formula from the TUI archive and its version-specific release URL. Save the output as `Formula/herdrlet-tui.rb` in the distribution tap to enable installs and upgrades. [Homebrew tap documentation](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap)

```sh
tui_archive=$(printf '%s\n' "$package_dir"/herdrlet-tui-v*-macos-arm64.tar.gz)
version_tag=v$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
sh scripts/tui-formula.sh "$tui_archive" \
  "https://github.com/minifish-org/herdrlet/releases/download/$version_tag/${tui_archive##*/}"
```

For iPhone and iPad distribution, use an Apple Distribution identity and an App Store Connect provisioning profile for `org.minifish.herdrlet`. Upload the resulting IPA to the matching App Store Connect app. TestFlight and the App Store handle updates for their respective builds. [App Store Connect uploads](https://developer.apple.com/help/app-store-connect/manage-builds/upload-builds)

```sh
HERDRLET_IOS_BUILD_NUMBER=1 sh ios/package.sh store \
  'Apple Distribution: Your Name (TEAMID)' app-store.mobileprovision
```

## Reproduce the local demo

Run these commands in a terminal using a temporary core. Leave the fixture shell running between both launches of herdrlet.

```sh
fixture=$(mktemp -d /tmp/hcv.XXXXXX)
export HC_SESSION=herdrlet-demo HC_SOCKET="$fixture/hc.sock"
export XDG_RUNTIME_DIR="$fixture/runtime" XDG_STATE_HOME="$fixture/state" XDG_CONFIG_HOME="$fixture/config"
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME"

hc run --bg --name herdrlet-fixture --no-parent -- /bin/sh -i
hc ls
cargo run --locked -- --socket "$HC_SOCKET"
```

Choose **herdrlet-fixture** and enter `echo before-close; echo $$`. Close the window. Run these commands from the same fixture shell.

```sh
hc get herdrlet-fixture
hc send herdrlet-fixture 'echo while-detached; echo $$'
cargo run --locked -- --socket "$HC_SOCKET"
```

Choose the same fixture and check the disconnected output and unchanged PID. To compare with the reference client, use `hc attach --observe herdrlet-fixture` at the same grid. Stop the disposable core using `hc server stop` in the same shell when finished.

## Integration

| Upstream | Pin | License |
| --- | --- | --- |
| NSH Rust APIs, AppKit, UIKit, GTK, and ratatui backends | [0.7.0, `3f8ecd8`](https://github.com/longbridge/nsh/tree/3f8ecd8b3c55ad6274c6babbf7ee55c4cd4ae359) | Apache-2.0 |
| nsh-ghostty | [`48f3164`](https://github.com/minifish-org/nsh-ghostty/tree/48f3164321e1720a923f750af96a5cec6a78d3f2), based on upstream [`f5df58f`](https://github.com/richerfu/nsh-ghostty/tree/f5df58f080ba6ea7e1049475663e61f06042393f) | Apache-2.0 |
| libghostty-vt | [1.0.1, `108cacb`](https://github.com/ghostty-org/ghostty/tree/108cacb17ed8990840cd14abfce43d8ed8503ca1) via the `ghostty-vt` and `ghostty-vt-sys` 0.9.0 Rust bindings | MIT upstream, Apache-2.0 bindings |
| Herdr Core | [0.1.23, `d214843`](https://github.com/herdrdev/herdr-core/tree/d21484342a1431b018f41e753b328ad049983649), installed independently | Apache-2.0 |
| Mobile SSH and Keychain | [russh 0.66.1](https://github.com/Eugeny/russh/tree/v0.66.1) with ring, [security-framework 3.7.0](https://docs.rs/security-framework/3.7.0/security_framework/) | Apache-2.0 (russh), MIT or Apache-2.0 (security-framework) |
| Terminal appearance detection | [terminal-colorsaurus 1.0.3](https://docs.rs/terminal-colorsaurus/1.0.3/terminal_colorsaurus/) | MIT or Apache-2.0 |
| App update verification and installation | [nsh-updater 0.7.2](https://docs.rs/nsh-updater/0.7.2/nsh_updater/) | Apache-2.0 |

- Cargo resolves the NSH 0.7.0 runtime with its 0.7.2 proc macro crate (commit `0c29b5e`). The desktop uses the upstream `GhosttyTerminal` with its Canvas renderer. The TUI uses the same libghostty-vt through `nsh-ghostty`'s provider with NSH's cell-based terminal view. The desktop widget's hidden input field and Canvas background did not work in the pinned TUI backend. Both paths feed raw bytes through `write_bytes`, with no local terminal process.
- The `nsh-ghostty` fork ends macOS terminal drags on mouse release or pointer cancellation. On iOS, it exposes Ghostty's key encoder to the shortcut row and forwards software Return while keeping the keyboard open.
- Sheprd's Apache-2.0 client exposes raw attachments. Its crate manifest depends unconditionally on `sheprd-terminal`, which in turn builds `alacritty_terminal`. herdrlet uses a small transport for the published generation 1 protocol instead. [Sheprd client at `3f7b25d`](https://github.com/sheprd-labs/sheprd/blob/3f7b25d30d12916a75bcd881a6d9712d50775607/crates/sheprd-core-client/Cargo.toml), [terminal dependency](https://github.com/sheprd-labs/sheprd/blob/3f7b25d30d12916a75bcd881a6d9712d50775607/crates/sheprd-terminal/Cargo.toml)
- The viewer consumes Herdr's initial ANSI paint and its subsequent raw stream in order. The Mac GUI requests up to 2,000 lines of history. Other frontends request up to 200 lines. The first paint carries reconstructed text, modes, and cursor. Core 0.1.23 writes replayed soft wraps as line breaks and forwards Kitty images during live viewing. Previously drawn images are absent from its first paint. A controlling viewer relies on its current window grid, so only one viewer should actively control the terminal when matching screen geometry matters. [Herdr protocol](https://github.com/herdrdev/herdr-core/blob/d21484342a1431b018f41e753b328ad049983649/schema/README.md)
- The local path opens the existing socket directly. Herdr's macOS app connection path can perform its own login-session handover. Direct dialing avoids that lifecycle behavior. The loopback SSH test used the published `hc connect` command. [macOS connector source](https://github.com/herdrdev/herdr-core/blob/d21484342a1431b018f41e753b328ad049983649/crates/herdr-core/src/platform/macos_session.rs)

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
```

### Linux desktop and TUI acceptance

Tested with Debian 13 ARM64 in Docker Desktop, Rust 1.97.0, Zig 0.17.0, and official `hc 0.1.23`. The native Linux client used GTK 4.18.6 under Xvfb. The TUI ran inside an interactive tmux PTY. Each test used a disposable Core and terminal.

| Behavior | GTK desktop | TUI |
| --- | --- | --- |
| Build | `cargo build --locked` | `cargo build --locked --no-default-features --features tui`. No GTK runtime linkage. |
| Local input | New shell, Ctrl+C, native copy and paste | New shell, Ctrl+C, Chinese text and emoji, bracketed paste, and scrollback |
| Resize | 84×32 to 67×24 | 78×32 to 62×26 |
| Close and reattach | The same shell PID kept running and accepted input after reopening | F10 restored the outer terminal. Reopening recovered output on the same shell PID. |
| Screen recovery | A changed alternate screen was restored with its cursor position. Captured pixels matched RGB(17,34,51). | Alternate screen switched away from and restored the primary buffer. Reattach recovered output written while detached. |
| SSH | A separate Docker host returned its hostname and `/root` from the GTK terminal | A separate Docker host returned its hostname and `/tmp`. Reconnecting recovered the same remote PID and output. |
| Short output load | Typed through 100-line bursts every 40 ms and made five round trips between two terminals | Typed and made two round trips during 4.26 MB of output over 14.59 s. Sampled RSS rose from 48 to 168 MB. |

Linux socket discovery also passed without `HC_SOCKET` or `XDG_RUNTIME_DIR`, using `/run/user/<uid>`. The TUI showed distinct errors for an untrusted SSH host key and rejected authentication.

The TUI displayed ANSI red and approximated arbitrary RGB through NSH's palette. Its cell renderer does not display Kitty graphics. Linux x86_64, Wayland, drag selection, live IME composition, interactive coding-agent sessions, and long-duration stability remain unverified. The TUI also passed the local input, resize, and reattach fixture on Apple Silicon macOS.

### macOS acceptance

Tested on an Apple M4 with 16 GB RAM, macOS 27.2.1, Rust 1.97.0 and `hc 0.1.23`. All commands and input went to disposable cores.

| ID | Result | Evidence |
| --- | --- | --- |
| A1 | PASS | `cargo build --locked` and `cargo run --locked` with the disposable `HC_SOCKET` opened a native AppKit window. On a fresh socket, **This Mac** offered **Start hc**. That button started the disposable Core, and closing the window left it running. |
| A2 | PASS | Created a shell with `hc run --bg`, listed it in the window, attached, typed a `printf` command and copied a known marker from the Ghostty view. The same output was available through `hc read`. Clicking a sidebar row focused that terminal for input, and ⌘N started zsh 5.9 in the fixture home. |
| A3 | PASS | Native selection, copy, paste, Chinese input and emoji passed. Resizing the window changed the grid from 117×30 to 99×24. The pinned Ghostty frame probe verified truecolor RGB(17,34,51), wide glyphs and cursor addressing. The 85×32 comparison below covers history, clipboard, IME, Vim's alternate screen and Kitty graphics, including the limits of Core's initial paint. |
| A4 | PARTIAL | Codex 0.176.0-alpha.10 copied a selected draft with Ctrl+C and Pi 1.6.0 copied selected text on mouse release. Both gestures wrote the expected text to the Mac clipboard from a local Mac Core and from a Debian Core over OpenSSH. The fixtures used an unsubmitted draft and a replayed synthetic session. Claude Code 2.1.158 responded to theme selection and advanced to login in the earlier test. Model responses and tool approvals were **NOT RUN**. |
| A5 | PASS | Window close exited herdrlet. The disposable terminal stayed at `t1`, PID 34806. The ticker advanced from 000060 to 000061 while closed. The reopened native view recovered the earlier marker and ticks through 000066. |
| A6 | PASS | Reattached to the same 80×24 alternate-screen terminal after its output changed. The native view copied `recovered-alt` and placed the next byte to yield `recovered-altZ`. The reference `hc attach --observe --history 30` reproduced the hidden primary screen, alternate content and cursor at row 1, column 15 after `Z`. |
| A7 | PASS | First launch connected directly to a separate Linux host over SSH with Core 0.1.22. The disposable terminal returned the remote hostname and `/tmp`, kept running while the window was closed, and accepted more input on the same PID after the app restored its saved target. Loopback tests also verified switching between saved local and SSH targets, host-key rejection, and authentication failure. |
| A8 | SHORT RUN PASS | The fixture wrote 200 lines of 99 bytes per batch with 50 ms sleeps, up to 600 batches. While it ran, native input wrote a marker and five round trips switched between two terminals. One-second post-detach RSS was 132 MiB from a 158 MiB pre-run sample. The five load samples were 19–30% CPU and 132–133 MiB RSS. The synthetic typing action took 0.81 s, including the automation's inter-key delays. Long-duration stability was **NOT RUN**. |
| A9 | PASS | Selecting a terminal set the size and enabled input. Switching and closing left the fixture live. Reconnection did not replay old input. |
| A10 | PASS | `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked` passed with seven tests. |

In the sidebar test, real OSC 7501 updates showed all five reported states and cleared the label when the report was removed. macOS accessibility exposed each state. Frame samples showed a moving Working marker and a still Idle marker. Closing the window preserved all three fixture processes.

The grouped sidebar test opened a local Core and an independent SSH Core at once. Both had a terminal with the same name and ID. Switching between them delivered input to the selected Core. Each group’s **+** opened a shell in that host’s home. Closing and reopening herdrlet restored both groups and preserved all six terminal processes.

A native test selected a terminal row and sent its first typed input exactly once. A real foreground program and directory changes updated the display name.

The Mac GUI's next and previous search actions moved between three results. The context menu scrolled to the beginning, copied a selection from the alternate screen, and pasted a UTF-8 marker into a disposable PTY.

#### Same-grid comparison

Herdrlet and Herdr.app 0.1.21 attached to the same two disposable terminals on `hc 0.1.23`. For each terminal, `hc get` confirmed the same process and an 85×32 grid. The read-only reference used `hc attach --observe --history 2000`.

| Case | Observed result |
| --- | --- |
| History and Find | Both GUIs found the marker on row 7 of a 320-row fixture. Typing the query immediately after ⌘F in herdrlet entered the entire query into Find and wrote zero bytes to the PTY. Escape returned focus to the terminal. |
| Clipboard | Both GUIs copied the three historical markers, Chinese text and emoji. Pasting the same two-line Unicode text produced identical 47-byte captures, including one pair of bracketed-paste delimiters. Herdrlet copied a live line spanning several screen rows as one line. |
| Simplified Pinyin | Both GUIs used the macOS input source to compose `nihao` and shorten the marked text with Backspace. The PTY received zero bytes until confirming `你好`, which produced six UTF-8 bytes once. Escape cancelled a second composition without sending bytes. A separate herdrlet test confirmed that Backspace after committing `你好` in Vim insert mode produced `你`. |
| Vim alternate screen | Both GUIs restored the alternate screen with the cursor at row 2, column 9. Copying the screen excluded the hidden primary-screen marker. The reference stream replayed the primary screen, entered the alternate screen and restored the same cursor position. |
| Wrapped history on reattach | The reference stream contained three explicit line breaks within a single historical fixture line. Herdrlet copied the line with breaks at exactly those positions after reattaching. |
| Kitty graphics | Both GUIs displayed all four quadrants of the live image and each acknowledged image 311 exactly once. On reattach, both restored the surrounding text. The reference initial paint contained the text and omitted the Kitty image data. |

To reproduce the IME check, run this in the disposable shell and select Pinyin in macOS.

```sh
(
    saved=$(stty -g)
    trap 'stty "$saved"' EXIT
    stty -icanon -echo min 1 time 0
    cat
)
```

Type `nihao` and verify a candidate appears before any text returns from `cat`. Commit the candidate and check that the committed text appears once. Compose another candidate and cancel with Escape. No additional text should appear. Use Ctrl+C to leave the fixture.

To exercise screen recovery by hand, start the shell fixture, set the client and the reference to the same grid and run a full-screen program such as `vim`. Switch away in herdrlet, advance the full-screen program from the reference client, detach the reference and open the terminal again in herdrlet. For remote verification, use the SSH invocation above with a known test host and run `pwd` and `echo hello` inside a disposable shell. The remote server's own `hc connect` retains its normal daemon startup behavior.

To reproduce the short output load, open the disposable shell for typing and run the following in the background. Type `echo input-through-load > /tmp/herdrlet-input-proof` on the fixture host, then switch back and forth between two disposable terminals while the output continues.

```sh
python3 -c 'import sys,time
for n in range(600):
    sys.stdout.write((f"HCV_LOAD {n:04d} " + "x"*84 + "\n")*200)
    sys.stdout.flush()
    time.sleep(0.05)' &
```
