# Herdrlet

A lightweight native client for [Herdr Core](https://github.com/herdrdev/herdr-core). Connect to local or SSH hosts, switch between persistent terminal sessions, and reattach after closing the client.

Herdrlet is an independent project. Your shells and coding agents run on the machines where Herdr Core is installed.

| Platform | Interfaces |
| --- | --- |
| macOS 14+ on Apple Silicon | Native GUI and TUI |
| Linux | GTK desktop and GTK-free TUI, tested on Debian 13 ARM64 |
| iOS and iPadOS 15+ | Experimental SSH client, built from source with Xcode |

## Install on macOS

On an Apple Silicon Mac with macOS 14 or later, install either client or both from the [Minifish Homebrew tap](https://github.com/minifish-org/homebrew-tap).

```sh
# Desktop app
brew install --cask minifish-org/tap/herdrlet
open -a Herdrlet

# Terminal client
brew install --cask minifish-org/tap/herdrlet-tui
herdrlet-tui
```

You can also [download the signed and notarized packages](https://github.com/minifish-org/herdrlet/releases/latest). Install [Herdr Core](https://github.com/herdrdev/herdr-core#install) on each machine that runs your terminals. See [Connect and use](#connect-and-use) for local and SSH setup.

## Build and run

Install Herdr Core on the machines where you want to run terminals. The current client was tested with Herdr Core 0.1.23.

The build pins Rust 1.97.0. On macOS, install the Command Line Tools for Xcode and rustup. The Apple Silicon build uses the upstream prebuilt Ghostty library.

On Linux, install a C toolchain, Zig 0.17.0, and rustup. The desktop also needs GTK 4.14 or newer and `pkg-config`. On Debian 13, install `build-essential libgtk-4-dev pkg-config` and put Zig on PATH.

```sh
git clone https://github.com/minifish-org/herdrlet.git
cd herdrlet
cargo run --locked
```

Run the TUI in an interactive terminal without GTK by selecting its Cargo feature.

```sh
cargo run --locked --no-default-features --features tui
```

You can also build both frontends with `--features tui` and select the TUI with `herdrlet --tui`.

## Connect and use

Herdrlet uses Ayu Light and Ayu Dark. Right-click **Hosts** on Mac or in the TUI, or long-press it on iPhone or iPad, to choose **System** (default), **Light** or **Dark**. Changes apply immediately and the app remembers the choice.

In System mode, Mac, iPhone and iPad follow live appearance changes. The TUI checks the outer terminal at startup and falls back to dark if the background is unknown. It uses true color when advertised, respects `NO_COLOR` and adapts to lower color depths. Programs can override the terminal defaults.

The Mac app and TUI display live inline images sent with the Kitty graphics protocol. The TUI uses colored half-blocks, so animations also work in terminals without native image support. For more detail, use a larger terminal window with true color.

Native windows use the system UI font. The embedded terminal starts at 14 pt in [JetBrains Mono NL](https://github.com/JetBrains/JetBrainsMono), the edition without programming ligatures. Chinese and emoji use system fallback fonts. The TUI uses the outer terminal’s font and size.

On Mac, right-click **Hosts** and choose **Terminal Font…**. On iPhone and iPad, long-press **Hosts** to find the same option. Enter an installed monospaced family and a size from 8 to 32, such as `Menlo 16`. **Reset** restores both defaults. On Mac, ⌘0 resets only the size. Text scaling applies on top of the saved size. Custom fonts use their own ligature settings.

On Linux, set `font_family` and `font_size` inside the existing `desktop` object in `~/.config/herdrlet/hosts.json` (or under `XDG_CONFIG_HOME`) and reopen the GUI. For example, use `"desktop": {"font_family": "DejaVu Sans Mono", "font_size": 16}`. Preserve the other settings in the file.

The sidebar groups terminals by the machine where they run.

- **This Mac** or **This computer** connects directly to its Core socket. Install [Herdr Core](https://github.com/herdrdev/herdr-core#install) on that machine for local terminals. If Core is installed and the connection fails, **Start hc** runs `hc server start` for the selected socket. A running instance is reused.
- **Connect over SSH** connects directly to Core on a Linux or macOS SSH host. Enter an OpenSSH alias or `user@host`. Set up key authentication and trust that host in OpenSSH first. Install Core on the execution host. The client starts `connect` through SSH without a PTY and looks for Herdr Core on PATH or in `~/.local/bin`.

Use **+** beside **Hosts** to add an SSH machine. The app remembers successful SSH addresses and opens each saved connection directly at launch. Click a terminal to switch to it. Each group shows only terminals running on that machine. SSH credentials and host trust stay in OpenSSH. Herdrlet saves its connection list in `~/.config/herdrlet/hosts.json`, or under `XDG_CONFIG_HOME` when set. Existing saved hosts load automatically on upgrade and are written to the new path on the next save.

Right-click an SSH machine and choose **Forget Machine** to remove its saved connection. Forgetting a machine closes Herdrlet’s connection. Its logout policy determines whether programs survive the last login.

Use a command-line argument to select an initial machine. Local connections honor `HC_SOCKET`, `HC_SESSION`, `XDG_RUNTIME_DIR`, and `XDG_STATE_HOME`. Supply a socket explicitly when using a custom path from the Core configuration.

```sh
cargo run --locked -- --socket /path/to/core.sock
cargo run --locked -- --ssh my-ssh-alias
```

Click **+** beside a machine’s name to start a shell in that machine’s home directory. The new-terminal shortcut uses the open terminal’s machine and its last reported working directory. If the directory is missing or inaccessible, the shell starts in that machine’s home directory. With no terminal open, the shortcut uses the last selected machine. Herdrlet prefers zsh and uses the host’s usual shell if zsh is unavailable.

Choose a terminal in the sidebar and start typing. If you open the same terminal on several devices, each can send input. Core uses the size of the most recently active client. Switching terminals or closing the client only detaches the view. Core owns the running program.

On Mac, a normal relaunch opens the last matching terminal, ready for input. An explicit `--socket` or `--ssh` skips this step. The Mac app also remembers sidebar width and visibility, terminal font family and size, and Option preferences.

In the Mac GUI, drag over text and press ⌘C to copy. This works in the shell and in Codex output and drafts. Press ⌘V to paste. When a program handles the mouse, hold Shift while dragging to select directly in the terminal. Shift-click extends a terminal selection. Drag past the top or bottom to scroll. ⌘-click opens an HTTP or HTTPS link, including live OSC 8 links.

The TUI sends drags to programs that request mouse input. Pi copies on release, and Codex copies selected output with Ctrl+C. For ordinary shell output in the Mac TUI, drag and press Ctrl+C. The Mac TUI accepts OSC 52 clipboard writes from local and SSH sessions. The Mac GUI accepts OSC 52 from SSH sessions.

In the Mac GUI, press ⌘F to search the terminal and its retained history. Use Return or ⌘G for the next match, Shift+Return or ⇧⌘G for the previous match, and Escape in the find field to close it. ⌘A selects the active screen and its scrollback. In an alternate-screen program it selects the alternate screen. Right-click for Copy, Paste, Select All, Find, and scroll actions. Hold Shift for the menu when the program captures the mouse. Choose **Use Left Option as Alt** or **Use Right Option as Alt** independently. Both start off. An enabled Option key sends Alt shortcuts, including word movement with the arrow keys in a legacy shell. Leave the other side off for accented characters.

| Action | macOS | Linux desktop | TUI |
| --- | --- | --- | --- |
| New terminal | ⌘N | Ctrl+Shift+N | Shift+F2 |
| Previous or next visible terminal | ⌘[ or ⌘] | — | — |
| Select by sidebar position | ⌘1 through ⌘9 | — | — |
| Toggle sidebar | ⌘B | — | — |
| Increase, decrease or reset terminal font | ⌘+ / ⌘− / ⌘0 | — | — |
| Close Herdrlet | ⌘Q | Close the window | F10 |

In the TUI, F2 goes to the focused program. Shift+Enter, Alt+Enter and Alt+↑ pass through when the outer terminal distinguishes them. Use Ctrl+J for a new line in Codex or Pi if the outer terminal sends plain Enter.

To read earlier output in the TUI, scroll over the terminal pane with a trackpad or mouse. Fullscreen Codex and Pi handle scrolling themselves. In a regular shell, the same gesture scrolls the terminal history.

Drag the sidebar’s right edge to adjust its width on desktop. Click the sidebar icon to hide or restore the list.

At widths below 408 points the sidebar hides automatically. Click the sidebar icon to open the sidebar over the terminal, then choose a row. Widening the client restores the previous sidebar setting and width.

The sidebar follows the current folder. In a folder called `herdrlet`, a shell shows `herdrlet`, Pi shows `π herdrlet` and Codex shows `>_ herdrlet`. A second Pi in the same folder shows `π herdrlet 2`. Status and elapsed time appear separately. Right-click a row or long-press it on mobile to **Pin** or **Unpin** within that machine.

**Done** marks a completed turn you haven’t seen. Opening its output in the foreground updates the shared read marker. Restoring a window at startup leaves the marker alone.

After a temporary disconnect, Herdrlet checks that the same Core and process are still available and retries with increasing delays. You can type as soon as the terminal reconnects, even when another device is using a different window size. **Reconnect** lets you retry a failed connection. Herdrlet warns when an SSH host reports that programs will stop at the last logout.

### Agent alerts

Herdrlet alerts you when an agent reports completion, asks for help or reports an error. A terminal you're already viewing in the foreground stays quiet. Opening or reconnecting restores pending counts without replaying alerts. Collapse a host or hide the sidebar to see its count.

- **Mac app** — Allow notifications when prompted. Completed turns have one chime. Approval, questions, sign-in and errors share a second chime. The Dock shows the pending count. macOS notification settings and Focus control delivery and sound.
- **TUI** — The outer terminal receives a bell (BEL) and controls how it sounds. The sidebar shows the agent's status.
- **iPhone and iPad** — A brief banner appears while the app is active. There are no push notifications.

Click a Mac notification or tap a banner to open the corresponding terminal and reply directly. Alerts show the host, the Core terminal name or number, and the event. Folder names, automatic titles, commands and output stay out of notifications.

### Drop or paste Finder files

In the Mac GUI, drop files onto the terminal or copy them in Finder and press ⌘V. A local shell gets quoted paths. For SSH, confirm the target machine and number of files. Core receives regular files in order, up to 8 MiB each. The paths are pasted together only if the whole transfer succeeds and the same terminal is still selected. Changing terminals cancels the pending paste. Files already received stay on the host.

### Paste an image

Copy a screenshot or a single image, then focus the terminal. On Mac you can also copy a PNG, JPEG, GIF, WebP or TIFF file in Finder.

- **Mac GUI and TUI** — Press ⌘V for a screenshot. The GUI also supports right-click **Paste**. For Finder items, the GUI follows the file behavior above. In the TUI, the outer terminal handles ⌘V first. Screenshots and single Finder images work in Ghostty 1.4. Use Ctrl+V in either client to pick the image from mixed content or if your terminal consumes ⌘V. With no image, Ctrl+V goes to the program.
- **iPhone and iPad** — Tap **Paste** in the terminal key row or press ⌘V on a hardware keyboard. These pick the image if the clipboard also offers text. Allow clipboard access if prompted.

Herdrlet sends one image up to 8 MiB to the selected terminal's host, including over SSH. A path copied as plain text stays text. The host needs no graphical clipboard or X11 forwarding. Core keeps the file with that terminal until its record is removed. Herdrlet pastes the host path followed by a space, leaving the draft unsubmitted. Codex can show an image marker and Pi can show the full path.

## iPhone and iPad

The iOS app connects directly to machines running Herdr Core over SSH. Install Core on the SSH host. The phone uses a full-screen terminal. A wide iPad window places the machine list beside it. The terminal key row includes **^C** for Ctrl+C and **⇧↵** for a new line in Codex or Pi (Ctrl+J).

1. Tap **+** in **Hosts** and enter `user@host` or `user@host:port`.
2. Tap **Copy SSH Key** and add that public key to `~/.ssh/authorized_keys` for the account on the host. Each iPhone or iPad keeps its own private key in its device Keychain.
3. Tap **Connect** and compare the displayed fingerprint with the host's SSH fingerprint before trusting it. The app rejects later changes to the trusted key. The device must be able to reach the host. Allow Local Network access when iOS asks for permission to connect to a LAN address.
4. Tap a terminal to attach. When returning from the background, Herdrlet reconnects to the terminal that was open. The remote process stays on its host, subject to the host’s logout policy. A fresh app launch restores the saved machines.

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

See [iPhone and iPad validation](docs/integration.md#iphone-and-ipad-acceptance) for the tested simulator and SSH paths.

## Contributing

Open an [issue](https://github.com/minifish-org/herdrlet/issues) with your OS, interface (GUI, TUI, or iOS), `hc --version`, and steps to reproduce. Remove SSH addresses, credentials, and private terminal output from logs and screenshots.

See [AGENTS.md](AGENTS.md) for project boundaries, [local checks](docs/integration.md#checks) for Rust changes and [agent checks](docs/agent-checks.md) for terminal regressions. Maintainers can follow the [release guide](docs/releasing.md).

## License

[Apache License 2.0](LICENSE).
