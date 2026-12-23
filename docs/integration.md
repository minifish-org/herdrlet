# Integration and validation

## Reproduce the local demo

Run these commands in a terminal using a temporary core. Leave the fixture shell running between both launches of herdrlet.

```sh
fixture=$(mktemp -d /tmp/hcv.XXXXXX)
export HC_SESSION=herdrlet-demo HC_SOCKET="$fixture/hc.sock"
export XDG_RUNTIME_DIR="$fixture/runtime" XDG_STATE_HOME="$fixture/state" XDG_CONFIG_HOME="$fixture/config"
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME" "$fixture/herdrlet-fixture"

hc run --bg --cwd "$fixture/herdrlet-fixture" --no-parent -- /bin/sh -i
hc ls
cargo run --locked -- --socket "$HC_SOCKET"
```

Choose **herdrlet-fixture** and enter `echo before-close; echo $$`. Close the window. Run these commands from the same fixture shell, using the address from `hc ls` if it differs from `t1`.

```sh
hc get t1
hc send t1 'echo while-detached; echo $$'
cargo run --locked -- --socket "$HC_SOCKET"
```

Choose the same fixture and check the disconnected output and unchanged PID. To compare with the reference client, use `hc attach --observe t1` at the same grid. Stop the disposable core using `hc server stop` in the same shell when finished.

## Integration

| Upstream | Pin | License |
| --- | --- | --- |
| NSH Rust APIs, AppKit, UIKit, GTK, and ratatui backends | [0.10.0](https://github.com/longbridge/nsh/releases/tag/v0.10.0) from crates.io, [`292a348`](https://github.com/longbridge/nsh/tree/292a3489fbffc1002c8f6b70df44212d704f5316) | Apache-2.0 |
| nsh-ghostty | [Herdrlet binding](https://github.com/minifish-org/nsh-ghostty) at `abefe553f2a4cd749d1f6fd1b678fcbf7803f6c7` | Apache-2.0 |
| libghostty-vt | [1.0.1, `108cacb`](https://github.com/ghostty-org/ghostty/tree/108cacb17ed8990840cd14abfce43d8ed8503ca1) via the `ghostty-vt` and `ghostty-vt-sys` 0.9.0 Rust bindings | MIT upstream, Apache-2.0 bindings |
| Herdr Core | [0.1.23, `d214843`](https://github.com/herdrdev/herdr-core/tree/d21484342a1431b018f41e753b328ad049983649), installed independently | Apache-2.0 |
| Mac clipboard and Option flags | objc2 0.6.5, objc2-foundation and objc2-app-kit 0.3.2, block2 0.6.2, libc 0.2.191 | MIT for objc2, Foundation and block2, Zlib or Apache-2.0 or MIT for AppKit, MIT or Apache-2.0 for libc |
| Mobile SSH and Keychain | [russh 0.66.1](https://github.com/Eugeny/russh/tree/v0.66.1) with ring, [security-framework 3.7.0](https://docs.rs/security-framework/3.7.0/security_framework/) | Apache-2.0 (russh), MIT or Apache-2.0 (security-framework) |
| Ayu palette reference | [ayu 9.1.0, `38fc9f5`](https://github.com/ayu-theme/ayu-colors/tree/38fc9f521ed30c130a7acd8261de2239e8b1989e/themes) | MIT |
| Embedded terminal typeface | [JetBrains Mono NL 2.304](https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304), unmodified regular, italic, bold and bold italic TTFs | [SIL Open Font License 1.1](../assets/fonts/OFL.txt) |
| Terminal appearance detection | [terminal-colorsaurus 1.0.3](https://docs.rs/terminal-colorsaurus/1.0.3/terminal_colorsaurus/) | MIT or Apache-2.0 |
| App update verification and installation | [nsh-updater 0.10.0](https://docs.rs/nsh-updater/0.10.0/nsh_updater/) | Apache-2.0 |

- Herdrlet and its independent Ghostty binding share one copy of the published NSH runtime. One keyed `GhosttyTerminal` consumes the initial paint and ordered output with `write_bytes`. A new attachment gets a fresh terminal, text input, and clipboard policy. Herdrlet owns the connection and flow control. Only Core creates PTYs and owns processes.
- The native NSH root registers the four NL faces before first render. Canvas takes the same family list and scaled size as `CellMetrics::measure_with_family`. Ghostty still owns cell widths. UI roles use NSH’s system font, with PingFang SC in the Apple cascade and optional Inter on Linux. The standalone TUI embeds no fonts. The Mac and iOS app bundles include `JetBrainsMono-OFL.txt`.
- Desktop and iOS use NSH Canvas and native input. One Ghostty render state owns all dirty flags and captures the complete frame at the start of each synchronized update. Cursor position and visibility can change on a clean grid. The TUI uses NSH's terminal widget with the same Ghostty session as its emulator. A bounded window of history keeps NSH at the live rows during page eviction. The existing right margin accommodates the scrollbar.
- The binding emits user input and automatic replies as separate byte events. Herdrlet uses automatic input when negotiated with Core. Program writes to the system clipboard (OSC 52) go through Ghostty and are limited to 96 KiB of plain text. The Mac GUI enables them for SSH sessions and the Mac TUI enables them for local and SSH sessions.
- Sheprd's Apache-2.0 client exposes raw attachments. Its crate manifest depends unconditionally on `sheprd-terminal`, which in turn builds `alacritty_terminal`. herdrlet uses a small transport for the published generation 1 protocol instead. [Sheprd client at `3f7b25d`](https://github.com/sheprd-labs/sheprd/blob/3f7b25d30d12916a75bcd881a6d9712d50775607/crates/sheprd-core-client/Cargo.toml), [terminal dependency](https://github.com/sheprd-labs/sheprd/blob/3f7b25d30d12916a75bcd881a6d9712d50775607/crates/sheprd-terminal/Cargo.toml)
- The viewer consumes Herdr's initial ANSI paint and its subsequent raw stream in order. The Mac GUI requests up to 2,000 lines of history. Other frontends request up to 200 lines. The first paint carries reconstructed text, modes, and cursor. Core 0.1.23 writes replayed soft wraps as line breaks and forwards Kitty images during live viewing. Previously drawn images are absent from its first paint. Core uses the last active client’s dimensions. With several clients of different sizes, only the active one is guaranteed to match the program’s grid. [Herdr protocol](https://github.com/herdrdev/herdr-core/blob/d21484342a1431b018f41e753b328ad049983649/schema/README.md)
- The local path opens the existing socket directly. Herdr's macOS app connection path can perform its own login-session handover. Direct dialing avoids that lifecycle behavior. The loopback SSH test used the published `hc connect` command. [macOS connector source](https://github.com/herdrdev/herdr-core/blob/d21484342a1431b018f41e753b328ad049983649/crates/herdr-core/src/platform/macos_session.rs)

## Checks

Run Rust checks during development. For a narrow change, add a test name filter to the last command. Use the full suite for shared changes. Each case runs once.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
```

The suite includes the desktop, TUI and single-frame drag tests. Skip separate default and TUI test runs. If feature selection or linking changed, [build](../README.md#build-and-run) only the variants that the client checks did not already build.

- For terminal behavior, choose one [Shell, Codex and Pi run](agent-checks.md). For Core or SSH changes, select the relevant [ignored test](#display-shared-sessions-and-input-2026-12-14). These are separate cases.
- Linux ARM64 builds both clients and checks TUI linkage on source pull requests. Manual Mac CI runs only the client scenario with clipboard access. Pushes, tags and releases start no jobs.
- Reuse results for unchanged inputs. If a check fails, fix the cause and run the affected case. Packaging and publication follow [Releasing](releasing.md).

## Regression notes

The following sections document specific bugs, fixtures and past results. Use a recipe only when it covers a gap in the checks above or helps reproduce a failure.

### Live images and the Mac sidebar

Ghostty decodes inline Kitty images and supplies their positions and layer order. The Mac GUI keeps the last loaded image visible until the replacement is ready. A resize can end synchronized output after a screen erase, so the binding holds the previous image through that gap. The TUI samples each visible cell twice and draws colored half-blocks while preserving text captions. File and shared-memory transfers are disabled.

A full-screen program can hide the cursor at the right edge. When the sidebar opens, the focused native input briefly remains at the wider grid's last column. The outer scroll view could follow it and keep the first columns clipped after Core had already resized. The Mac GUI now clips the terminal directly in its panel. Ghostty handles scrollback. The TUI and mobile layouts retain their scroll views.

The [Mac GUI check](agent-checks.md) uses a private shell to position the hidden cursor, clicks both sidebar buttons and compares the native terminal's position, width and visible origin with the initial values. Checking the Core grid alone missed this regression.

### Automatic terminal names

The sidebar uses the foreground directory reported by Core, then the launch directory, then the terminal address. Only Pi (`π`) and Codex (`>_`) get a prefix. Title events still advance the catalog sequence, so spinner frames never change the row or its number. No name is written back to Core.

In the disposable shell above, try `cd /tmp`, start Pi or Codex, then exit the agent. Check that the row follows the directory and the agent marker disappears on return to the shell. Open another shell in the same directory to check the numeric suffix.

### Agent alerts (2026-12-18)

Core 0.1.23 increments the turn whenever an agent leaves `working`, including cancellation, a request or an error. Only a reported `done` produces the completion chime. A live status change is distinct from a snapshot, a read-marker edit, a title change or a progress update. The client keeps one pending entry per live terminal and uses its Core and process identity when opening it.

Use the disposable Core from the local demo. On macOS run the app bundle from the build directory. The bare Cargo executable lacks the notification bundle and sounds. On the test Mac, opening a copy under `/tmp` returned `UNErrorDomain 1`.

```sh
stage=$(sh scripts/package-macos.sh --local)
"$stage/Herdrlet.app/Contents/MacOS/herdrlet" --socket "$HC_SOCKET"
# After closing the GUI, repeat the check in the TUI.
"$stage/herdrlet-tui-macos-arm64/herdrlet-tui" --socket "$HC_SOCKET"
```

Run this in **herdrlet-fixture** and switch away from the terminal before the first request.

```sh
for phase in working blocked:kind=permission working done working error working idle
do
    printf '\033]7501;state=%s:app=fixture\033\\' "$phase"
    sleep 5
done
```

Allow notifications when macOS asks. Expect a request, completion and error in that order. Keep the fixture in view for a second pass and expect silence. A repeat while already in the same state should also stay quiet. Close the client while the request is pending, reopen it, and check the count without a second alert.

Verified with isolated Core 0.1.23 sessions on an Apple M4 running macOS 27.2.1.

- A separately identified test app delivered `Complete.wav` and `Needs-Input.wav` to Notification Center. The Dock count cleared when work resumed. Clicking a request opened the terminal with its original PID. Focus muted both sounds. Audible playback remains **NOT RUN** with Focus off.
- A tmux capture recorded one BEL per new background event. In Codex 0.178.0-alpha.5, `!sleep 1 && echo $((13237 + 9842))` returned 23079 and reported `done`. A missing provider key reported `error`. Each rang once. The sign-in screen, an offline retry and Esc cancellation stayed quiet.
- Pi 1.10.0 rang once for its offline project trust prompt at turn zero. Its local `!` command returned the same result but stayed `idle`, so no completion alert fired.
- The iPhone 17 simulator on iOS 27.2 used SSH to the disposable Core. Tapping opened the corresponding terminal, new work cleared the banner, and a pending request timed out after five seconds. Resume did not replay earlier alerts. Both iOS ARM64 targets built. Physical devices and paid model turns were **NOT RUN**.

### Interactive restore (2026-12-21)

Use the disposable Core above and run the Mac app without `--socket` in an isolated `XDG_CONFIG_HOME`, with `HC_SOCKET` still set. Select the fixture, quit the app, then open `hc attach t1` in a differently sized terminal. Relaunch the app. Check the PID and grid with `hc get t1` before typing, then enter `echo $$` directly into the restored Mac window. The output should reach both clients. Quit the Mac window and type again in the first client. The same shell should respond throughout.

On Core 0.1.23, the Mac window restored the original shell without changing its 111×38 grid or its read marker. Both relaunch and a forced disconnect allowed immediate typing. The first command used the Mac pane’s size and the reference client remained interactive after the Mac window closed.

For the TUI, a temporary Unix socket relay dropped both the catalog and terminal connections to the disposable Core. The TUI had a 66×28 pane. A second client stayed attached at 111×38, 45×38, 111×20, 45×20 or 66×28. In all five cases the first command after reconnect reached the original PID and restored the 66×28 grid. Keep the outer scroll indicators hidden during replay. Otherwise a taller screen can cost the TUI a column and prevent it from matching the initial grid.

On an iPhone 17 simulator running iOS 27.2, XCUITest long-pressed the SSH fixture, checked the Pin action, cancelled and opened the terminal. Tapping the software keyboard ran `pwd`. With the app in the background, a second client used 111×38. Returning to the app preserved that size until a tap opened the keyboard. Typing `tty` returned the device path at 45×20. Both commands ran on the same shell PID over loopback OpenSSH. The ARM64 device build compiled. Physical iPhone testing was **NOT RUN**.

### Display, shared sessions and input (2026-12-14)

[Herdr App 0.1.21](https://github.com/herdrdev/herdr-app/tree/v0.1.21) provided the interaction reference. Herdrlet uses the [Core protocol](https://github.com/herdrdev/herdr-core/blob/d21484342a1431b018f41e753b328ad049983649/schema/README.md) and [shared label conventions](https://github.com/herdrdev/herdr-app/blob/v0.1.21/docs/labels.md) directly.

- **Display.** Launch and attach requests include the actual foreground, background, cursor and physical cell dimensions when available. Changed values use FACTS. FOCUS follows the foreground terminal, including its Find field. The binding suppresses the equivalent in-band reports. On a Retina Mac, a disposable 85×32 terminal reported 16×36 pixels per cell and 1360×1152 pixels for the grid via CSI 16 t and CSI 14 t.
- **Colors.** The editor foreground and background, sidebar and panel use Ayu's editor and UI colors. Herdrlet adjusts small labels and light ANSI colors for contrast and uses translucent amber selections. The NSH root supplies the appearance and tokens for Canvas, the TUI and the Core display facts. Ghostty changes its defaults without clearing OSC 4, 10, 11 or 12 overrides. Explicit RGB pairs and block graphics retain their colors. For unpaired text below 4.5:1, Canvas and true-color TUI adjust only the displayed ink.
- **TUI.** NSH 0.10 reduces text to named hues even with 24-bit output. The binding passes exact foreground/background pairs through literal cell fills. Herdrlet resolves them on the visible terminal and tints NSH's final text selection. NSH still handles layout, scrolling, input and drawing. In System mode, the TUI samples the outer palette at startup and checks `COLORFGBG` if the query fails. Use `COLORTERM=truecolor` for a capable terminal that does not advertise it. Without true color, NSH uses the outer palette and available depth.
- **Shared input.** Every attachment accepts input. Sidebar selection, keyboard switching and notification clicks use the same path. Automatic recovery and Mac relaunch set `resumed` on `terminal.attach`. If another client is active, decode the initial paint at the grid returned by Core, then fit the local pane. The temporary layout and automatic focus do not claim the other client’s size. Typing, a subsequent focus gain or a resize makes the client active under [Core’s viewer rules](https://github.com/herdrdev/herdr-core/blob/d21484342a1431b018f41e753b328ad049983649/crates/herdr-core/src/viewers.rs).
- **Recovery.** Recheck the Core ID, address, creation time and PID. Retry transient failures at 0.25, 0.5, 1, 2, 4, 8 and 15 seconds. A disconnect discards pending input and uploads. Restoring a saved Mac selection alone leaves the read marker unchanged. Viewing an actual paint in the foreground advances `herdr.seen` at most once per visible turn. Pinning changes only `herdr.pinned`. The SSH logout warning requires an explicit false value in the hello response.
- **Input.** AppKit supplies left and right Option flags through an app-local event monitor. Ghostty encodes the keys. Live OSC 8 targets and visible HTTP(S) links support Command-click. Core 0.1.23 omits hidden OSC 8 targets from the initial replay. Finder file URLs and plain clipboard text follow separate paths. The new-shell shortcut passes the reported directory as a separate argument to a host-side check before issuing a single run request.

Run the opt-in test with `hc` on PATH. It creates a private socket, HOME and state directory, checks input from two clients at different sizes, stale identities, resume, directory fallback and shared labels, and stops only its own Core.

```sh
cargo test --locked --all-features core::live::interactive_resume_resize_and_shared_labels -- --exact --ignored
```

To repeat the visual check, start Codex in the disposable demo shell, leave a mixed Chinese and English draft unsubmitted, and change the system appearance. Open Find and close it with Escape. For a mobile test, connect only to a dedicated SSH fixture.

On an iPhone 17 simulator (iOS 27.2), the first SSH setup against a loopback OpenSSH server verified its host fingerprint and reused the saved key after relaunch. The Codex PID and draft survived backgrounding and returning to the same iOS process. The two-file SSH drop check used NSH's headless driver, real OpenSSH and Core. Cancel and switching during a delayed upload produced no pasted paths. Physical iOS devices and a separate remote host were **NOT RUN**.

On macOS the default, all-feature and standalone TUI test runs passed 22, 25 and 24 tests respectively. Both opt-in tests passed separately. In a dedicated tmux 3.8a session, resizing the Core grid from 79×34 to 69×29 and switching focus twice left the terminal ready for immediate input. Core received FOCUS values 1, 0, 1, 0, 1. Background keystrokes stayed out of the PTY. Closing both native clients left the Codex process and its unsubmitted draft intact.

To repeat the mobile SSH test, use an isolated SSH server and a disposable Core. Create the shell with `hc run --bg --name mobile-fixture --no-parent -- /bin/sh -i` on that Core. The test account's command wrapper must write `HERDRLET_MOBILE_SSH_STDERR` to stderr and then run `exec hc connect` against the same Core. Export `HERDRLET_TEST_SSH_ADDRESS` (user@host:port), `HERDRLET_TEST_SSH_FINGERPRINT` (the server's SHA256 fingerprint) and `HERDRLET_TEST_SSH_KEY` (path to the disposable OpenSSH private key).

```sh
cargo test --locked --all-features wire::mobile::tests::connects_to_real_herdr_core -- --exact --ignored
```

A local scheduling comparison on Apple M4 used the NSH headless debug build and 8,332,800 bytes of mixed ANSI output per run. All 390 input events reached the test process across six runs. The existing eight-event limit yielded 11.77–12.42 ms p95 from injected text to PTY receipt. Adding a 6 ms cap yielded 12.04–12.63 ms. The scheduling limit stayed unchanged. These measurements exclude native keyboard and display latency.

### Mouse selection in the Mac GUI (2026-12-21)

Start `codex` in the disposable demo shell and run `!printf 'CODEX_SAMPLE 中文文本 END\nsecond_line_456\n'` in Codex. Leave the following pastes unsubmitted.

1. Drag across both output lines and press ⌘C. Paste into the empty draft with ⌘V. Check for both lines in order, with one newline and no prompt characters. Repeat with a backward drag and with text in the draft.
2. Shift-drag over the first line, then drag normally over the second. ⌘C should copy only `second_line_456`. Open Find with ⌘F and start a new drag directly on the output. The first drag should work.

On Core 0.1.23 with Codex 0.179.0-alpha.5.1, the Mac GUI matched the expected clipboard text in 20 local trials and 10 over loopback OpenSSH. The connection recorded no focus loss during the drags. A local selection takes priority. For a program-owned selection, Ghostty encoded ⌘C as `CSI 99;9u` under Codex's negotiated keyboard mode. An ordinary shell with no selection received no bytes. Pi 1.10.0 also copied and pasted a mixed Chinese and English draft. These checks used no model calls.

### Agent input and image paste

[Herdr Desktop](https://github.com/herdrdev/herdr-app/blob/3b155aa71d8945d8fc3c5fbeb2be9ac711ce7885/src/terminal.rs#L988-L1024) distinguishes copied files, text and screenshots. Herdrlet connects directly to each Core, so a remote terminal may also be named `t1`. Screenshot pastes on both local and SSH terminals use [`terminal.put`](https://github.com/herdrdev/herdr-core/blob/d21484342a1431b018f41e753b328ad049983649/crates/herdr-core/src/put.rs#L8-L83) on the selected host. Core keeps up to 8 MiB per image with the terminal record. Ghostty pastes the returned path and a space only while the original attachment is current. Displaying Kitty graphics is independent of this operation.

In the disposable demo environment above, run each CLI in its own terminal.

```sh
hc run --bg --no-parent --name codex-paste -- codex
hc run --bg --no-parent --name pi-paste -- pi
cargo run --locked -- --socket "$HC_SOCKET"
cargo run --locked --no-default-features --features tui -- --socket "$HC_SOCKET"
```

1. Open each terminal in turn. Type a word, insert a newline with Shift+Enter or Ctrl+J, then type another.
2. [Paste a screenshot](../README.md#paste-an-image) and type another word. Check for a Codex image marker or a separate, readable Pi path. Leave both drafts unsubmitted.
3. Repeat over SSH from the Mac and iOS. On iOS use the key row for **⇧↵** and **Paste**. The native long-press menu handles text. Switch terminals or background the phone during a slow transfer and check that no path appears in the next attachment.

On 2026-12-13 the Mac GUI, standalone Mac TUI and iPhone 17 simulator (iOS 27.2) ran against Core 0.1.23, Codex 0.177.3 and Pi 1.10.0. Tests used local IPC on Mac and loopback OpenSSH with `hc connect`. The uploaded PNG matched the original SHA-256 on all three clients. Both CLIs stayed idle at turn zero. A raw terminal received Shift+Enter, Alt+Enter, Alt+↑, F2 and subsequent input. The all-feature run passed 14 tests. The opt-in OpenSSH test passed separately.

- Mac checks covered Finder filenames, TIFF conversion, the 8 MiB boundary, failed uploads and switching during transfer. Both archives from `sh scripts/package-macos.sh --local` passed checksum and signature checks. The extracted binaries passed image paste and Codex F2 tests. The active Pinyin input method sometimes inserted a space between Chinese and digits, also reproduced on 0.1.4.
- For a headless SSH check, copy a PNG in Finder. Finder can supply a file reference (`file:///.file/id=…`) that requires `NSURL.filePathURL` before checking the extension. An isolated Debian 12 container ran Core 0.1.23, Codex 0.176.0-alpha.10 and Pi 1.6.0 over OpenSSH without X11. Before the fix, the TUI forwarded Ctrl+V and Codex reported an X11 timeout. After the fix, the Mac TUI and GUI pasted the host path and the PNG hashes matched. A deleted reference produced a local error in the regression test.
- On the simulator, **Paste** picked the PNG even when it also had a filename. Backgrounding during transfer prevented a late paste. The simulator denied paste without showing the permission dialog. Herdrlet displayed the error and paste worked with **Paste from Other Apps** set to **Allow** on the test device.
- In rapid XCUITest sequences, the simulator's paste banner temporarily took keyboard focus. Some keystrokes did not reach Herdrlet. A separate UIKit field also missed ⌘V. Waiting for the banner to clear between attempts verified three touch pastes and three keyboard pastes in a row. Physical iOS devices, a separate physical host and model calls were **NOT RUN**.

### Mac TUI input checks

- Type `abc`, press Enter, wait for the next prompt, and type `!pi` without submitting it. On NSH 0.10.0 the default terminal binding selected the hidden field's old text and requested an empty insertion. The TUI backend applies the selection but lacks `Command::InsertText`. The first real edit then looked like the expected clear. A raw reader received `abc\rpi`. Herdrlet routes Enter through the focused terminal's Ghostty encoder, preserving `abc\r!pi`. Keep the two-frame input test when upgrading NSH and retest its native clear before removing this workaround.
- In Ghostty 1.4.0 with its default [paste binding](https://ghostty.org/docs/config/keybind/reference#paste_from_clipboard), ⌘V on a screenshot reached Herdrlet as Command+V. Finder copies arrived as bracketed, shell-escaped paths. The TUI accepts the latter only when the path matches a single image file URL on the Mac pasteboard. Copying the path as text did not upload anything. Both forms produced matching image hashes over SSH to Debian without X11.
- Scroll over Codex after several local `!echo` commands, then over Pi's `/hotkeys` output. In Ghostty, Codex 0.177.3 scrolled back from marker 14 to 7 and returned to 14. Pi 1.10.0 scrolled in both fullscreen and regular modes. A shell without mouse reporting kept its own scrollback. The wheel stayed in the pane under the pointer.
- With the same CLIs and Core 0.1.23, the 0.1.3 fork and 0.1.4 could scroll inline output but missed fullscreen wheel events. In regular mode Pi could also disconnect on 0.1.4 when it cleared history during a split synchronized redraw. The binding now checks the live scrollback before reading a row from the held frame.

### NSH 0.10.0 regression checks

NSH 0.10.0 includes both fixes previously carried in Herdrlet's 0.7.0 fork. [#5825](https://github.com/longbridge/nsh/pull/5825) frees deleted views when switching terminals and keeps detached views available for reinsertion. [#6054](https://github.com/longbridge/nsh/pull/6054) dispatches wheel events to the nearest enabled listener. The binding forwards them through Ghostty when the program requests mouse reports. Otherwise NSH scrolls the terminal history.

Run these checks in the [NSH repository at `292a348`](https://github.com/longbridge/nsh/tree/292a3489fbffc1002c8f6b70df44212d704f5316). The integration suite uses default features and includes `examples/counter/App.tsx` from the repository at compile time.

```sh
cargo test --locked -p nsh-platform-tui --no-default-features --features run-app --lib replacing_views_only_retains_live_nodes
cargo test --locked -p nsh-platform-tui --features run-app --test tui wheel_listener
```

On 2026-12-17 the view lifetime test and both wheel tests passed with the published TUI code and the matching counter fixture. In a 112×34 tmux session on Apple Silicon, a disposable Core 0.1.23 ran an alternate-screen mouse reader and a shell with 100 numbered lines. The reader got one SGR report per wheel event over its pane and none over the sidebar. The shell scrolled through history. After 80 round trips between the two terminals, resizing the pane from 82×32 to 72×27 and reopening Herdrlet preserved both terminal IDs and PIDs. The shell showed output written while detached.

In the standalone Mac TUI, Pi 1.10.0 scrolled through `/hotkeys` in both directions and retained an unsubmitted draft across switches. The Codex sign-in menu responded to arrow keys. Both processes survived closing the client. In the Mac GUI, ⌘1 and ⌘2 switched input between terminals. Toggling the sidebar with ⌘B changed the grid from 85×32 to 114×32 and back. Closing Find with Escape restored terminal input.

NSH 0.10.0 also binds F2 and Alt+Up. While the terminal has focus, Herdrlet gives Ghostty priority for these keys so it can follow the program's keyboard mode. A raw reader on Core received `ESC O Q` for F2 in legacy mode and `ESC [ Q` after enabling Kitty disambiguation with `CSI > 1 u`. All 12 mode cycles passed across 24 terminal switches.

Xcode 27.2 built both iOS ARM64 release targets. On an iPhone 17 simulator, **Copy SSH Key** put an Ed25519 public key on the pasteboard. After adding that key to a disposable loopback SSH server and checking its host fingerprint, a long press on `NSHclipboard` followed by **Copy** put the exact 12 bytes on the pasteboard. Physical iOS devices were **NOT RUN**.

The updater and mobile SSH client now share `curve25519-dalek` 5.1.0, removing 4.1.3 flagged by [RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620.html). On 2026-12-17 `cargo audit` reported no vulnerabilities in either lockfile. Both retained the [chrono](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) maintenance warning and Herdrlet retained the [bincode](https://rustsec.org/advisories/RUSTSEC-2025-0141.html) warning. Versions 0.7.2 and 0.10.0 of `nsh-updater` both verified the Mac example's manifest signed with a disposable key and rejected a modified copy.

### Independent binding checks

Use `cargo tree --locked --all-features -i nsh-core` in Herdrlet to check that the binding and platform backends resolve the same NSH types.

When binding code changes, run [nsh-ghostty's checks](https://github.com/minifish-org/nsh-ghostty#build-and-test) once in its own checkout or manual workflow. Herdrlet tests its use of the binding. The `scrollbar_leaves_the_last_column_and_next_row_intact` and `true_color_survives_hover_and_live_appearance_changes` tests check the NSH TUI's rendered cells, including selection and a program-defined swatch.

The all-feature suite includes `tui_drag_in_a_single_frame_reaches_the_program_inside_scroll_views`. On binding `5707117` the first move could start a parent scroll before the next draw acknowledged the terminal's responder claim. The program saw a press at column 20 and a release at 12. With NSH pan activation on the tracking layer, it receives the press at 20, movements at 12 and 5, and one release at 4.

The [agent checks](agent-checks.md) send a drag over `SHELL_SAMPLE 中文文本 END` and a Shift-drag over the corresponding Codex output. The last movement stops two cells before mouse-up. On `f3b6e6c` both local selections ended in ` E`. Ghostty's release event ends the gesture without updating its selection. The binding now applies the final cell through Ghostty's drag event first.

For ordinary Codex drags, compare the same mouse reports under `hc attach`. On Codex 0.179.0-alpha.5 the right boundary is exclusive. A drag between columns 5 and 19 of `    second_line_456` highlights `second_line_45` in both clients. Dragging between 5 and 20 highlights all 15 characters, in either direction. The same boundary applies to Chinese text. Adding motion at mouse-up did not change that behavior. The test targets the boundary after the final character for Codex and the final cell for Pi and local Ghostty selection. Keep these CLI-specific expectations in the test.

| Environment | 0.1.4 baseline with isolated Core 0.1.23 |
| --- | --- |
| macOS 27.2.1, Apple M4 | Default and standalone TUI builds, formatting, Clippy and all-feature tests passed. Ten tests passed in the standard all-feature run. The opt-in OpenSSH test passed separately. The all-feature debug link warned about the compact unwind table size. |
| Ubuntu 24.04 ARM64 in Docker, GTK 4.14.5 under Xvfb | The standalone desktop linked GTK. The TUI had no GTK linkage. Formatting, Clippy and nine all-feature tests passed. Typing, Ctrl+C, paste, resize from 84×32 to 67×24, close and reattach worked in GTK. The shell counter advanced while the window was closed. |
| Mac GUI | Verified ANSI styles, Chinese, emoji, selection, copy, paste, Find, live inline Kitty graphics and resize from 85×32 to 74×27 and back. A raw program received one cursor report. An alternate screen changed while detached, then reopened on the original PID. Its text and cursor at row 6, column 18 matched `hc attach --observe` at 85×32 before and after new input. |
| Mac GUI input | A raw reader received the exact 654-byte mixed text sample. With an empty field, after ASCII, after Return and after a space, Pinyin composition and Backspace produced no bytes until confirmation. Committing `你好` sent exactly six bytes each time. |
| Mac GUI over loopback OpenSSH | A separate Core reported its fixture directory and echoed Chinese text and a pasted emoji. Reopening recovered the same terminal and PID, including output written while detached. The GUI distinguished an untrusted host key from rejected client authentication. A separate physical host was **NOT RUN**. |
| macOS and Linux TUI in tmux | Input, Ctrl+C, resizing, narrow overlays, switching, reattach and restoring terminal settings on exit passed. At 112×34, a producer wrote 350 batches of 128 lines, each with a 12-byte prefix, 82 ASCII characters and LF. It paused 40 ms per batch. Both runs showed the last batch, accepted input and completed two round trips to another terminal during the 4,256,000-byte workload. Both PIDs survived. The producer ran for 15.29 s on macOS and 15.03 s on Linux, including sleeps. Long-duration memory stability was **NOT RUN**. |
| Agent CLIs on macOS | Codex 0.177.1 navigated the sign-in menu. Claude Code 2.1.158 navigated the theme selector. Pi 1.9.1 edited an unsubmitted mixed ASCII, Chinese and emoji draft and preserved it across switching. Model calls and tool approvals were **NOT RUN**. |
| iOS 27.2 | Xcode 27.2 built the ARM64 device and simulator release targets. The simulator package passed signature verification. A copy with a separate bundle ID opened the Hosts screen on an iPhone 18 Pro simulator. A UIKit keyboard fixture passed Backspace, marked text and Chinese commit. Touch selection and physical devices were **NOT RUN**. |

The 0.1.4 TUI supported application cursor mode and bracketed paste. That build lacked full Kitty keyboard reporting and image rendering. The current TUI [renders live images](#live-images-and-the-mac-sidebar). Full Kitty keyboard reporting remains unsupported.

## Earlier validation

The sections below record historical results with the previous terminal binding. They describe the listed builds and provide manual test recipes. See [independent binding checks](#independent-binding-checks) for the current implementation.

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

The TUI displayed ANSI red and approximated arbitrary RGB through NSH's palette. Its cell renderer at the time did not display Kitty graphics. Linux x86_64, Wayland, drag selection, live IME composition, interactive coding-agent sessions, and long-duration stability remain unverified. The TUI also passed the local input, resize, and reattach fixture on Apple Silicon macOS.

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

In the sidebar test, real OSC 7501 updates showed all five reported states and cleared the label when the report was removed. macOS accessibility exposed each state. Closing the window preserved all three fixture processes.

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

In a real Ghostty 1.4.0 window, the Mac TUI passed a primary-button drag to each of two isolated Core 0.1.23 sessions. Pi 1.9.1 copied the selected marker on release. Codex 0.177.1 showed its copy prompt after dragging over its output, then Ctrl+C wrote the selection to the Mac clipboard through OSC 52.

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
### macOS updater

Two ad hoc signed test bundles used the same macOS release executable and a loopback feed signed with a disposable key. The app rejected a modified manifest and a modified archive. It staged the valid update, installed it on quit, and skipped the download after reopening at the new version. Both app processes connected to the same disposable Core. Its terminal retained its PID and output. The updater stored preferences under `Application Support/org.minifish.herdrlet`.

### iPhone and iPad acceptance

The embedded SSH client passed a live OpenSSH/Herdr Core 0.1.23 fixture on macOS. The test exercised host key verification, rejected authentication, real input/output, separate stderr, and reattachment to the same terminal and PID. The ARM64 device and simulator release builds passed with Xcode 27.2 and iOS SDK 27.2. The simulator app launched and rendered its initial screen on an iPhone 18 Pro and an 11-inch iPad Pro (M5) using runtime 27.2 (24B8117). A separate iPhone simulator test using the app's SSH transport confirmed that Keychain retained the device key across launches, host key verification worked, and the client authenticated over OpenSSH and negotiated Herdr Core 0.1.23. Interactive SSH onboarding and physical-device installation are **NOT RUN**.

### Apple terminal adapter

- The macOS GUI and iOS app use the same Ghostty Canvas component. The earlier Herdrlet build subscribed to its raw data event to preserve UTF-8 text, escape sequences, and legacy mouse bytes through the Core transport. Each attachment mounts a new text input so pending composition stays with its original terminal.
- The Mac TUI uses NSH's cell-based terminal and Ghostty's emulator provider. NSH's emulator interface covers bracketed paste and application cursor mode. Full Kitty keyboard reporting and clipboard write events need additional API support. That build used a separate macOS parser for OSC 52 clipboard writes.
- The UIKit adapter forwards text, marked composition, paste, Backspace, and Return. Herdrlet's mobile accessory row sends the listed control keys through Ghostty. Finger dragging scrolls the terminal. The current UIKit hover bridge does not report a held mouse button, which the component needs for pointer drag selection. Finger selection uses NSH touch events independently of mouse reporting.

With fork commit `3d86f8c` on Apple Silicon macOS 27.2.1, a disposable Core
confirmed native GUI startup, catalog and event delivery, and terminal survival
after exit. The TUI passed Backspace, byte-exact multiline UTF-8 paste, and
reattachment to the same terminal through a tmux PTY. The iOS ARM64 release
binary built with Xcode 27.2. The fork's keyboard fixture passed on iPhone 18 Pro
and iPad Pro 11-inch (M5) simulators using iOS 27.2. It checks UIKit Backspace,
marked-text deletion, and committed Chinese text through both data events.
Native macOS clipboard and IME interaction and physical iOS devices were not
exercised in this round.

On an iPhone 17 simulator (iOS 27.2), XCUITest tapped the system keyboard
in the packaged app over loopback SSH to a disposable Core 0.1.23 terminal
in raw mode. For `l`, `s`, three Backspaces, `a`, Backspace and Return,
the old adapter (`18a9950`, also found in the archived 0.1.2 build 3)
delivered `6c 73 61 0d`. The build 5 simulator app (`3d86f8c`) delivered
`6c 73 7f 7f 7f 61 7f 0d`, including one DEL after the field was empty.

### iOS touch selection

The first simulator tests used a local checkout of `herdrlet-fixes`.
The earlier build pinned the tested changes at `7105b42`. The terminal used Ghostty
for word and range selection, NSH touch responders for the handles, and
the UIKit edit menu provided by NSH. When the keyboard is hidden, a read-only menu
host keeps the selected row in place.

On the same iPhone 17 simulator and isolated SSH fixture, XCUITest dragged
both handles, copied `second line sample`, and selected across a hard line
break into `Chinese 中文`. Clipboard reads preserved the newline and wide
characters. Select All included scrollback. With mouse reporting enabled,
selecting and copying `row30 test` sent no input. A swipe produced only
wheel events. The keyboard stayed hidden, and selecting `row22` after
scrolling back returned that row. Pasting `line` and tapping Backspace
delivered `6c 69 6e 65 7f`. With bracketed paste enabled, a single Paste
sent `ESC [ 200 ~`, the text, and `ESC [ 201 ~` once. Physical-device
gestures are **NOT RUN**.
