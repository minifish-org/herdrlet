# Herdrlet

A lightweight native client for Herdr Core. Keep it independent, terminal-first and small. Use `rg` and targeted file reads. Preserve unrelated changes.

## Product boundaries

- Write app and UI logic in Rust using NSH. Use [nsh-ghostty](https://github.com/minifish-org/nsh-ghostty) for the terminal. Ghostty owns emulation. NSH draws the native Canvas and the TUI widget.
- Herdr Core (`hc`) owns processes, PTYs, identities and agent status. Use real CLIs, local IPC or `hc connect` over verified SSH without a remote PTY. Never bundle or patch Core, parse screens for agent state, or add a local process supervisor.
- Keep one active terminal with a compact switcher. Avoid IDE and chat features. Preserve IME, selection, clipboard, keyboard forwarding, F2, Shift+F2 and F10.
- Switching, detaching and closing must keep the remote process alive. Discard stale attachment events and bound queues. Destructive actions need explicit intent.
- For protocol or dependency changes, check the pinned upstream source, licenses and [integration notes](docs/integration.md). Verify the installed `hc` schema when changing the wire protocol. Keep revisions locked. Never edit Cargo caches.

## Development

- Test each case once per change. For Rust, run [formatting, Clippy and locked tests](docs/integration.md#checks). Choose a focused filter or the full all-feature suite. Do not repeat it under default or TUI features. Add a regression case for a bug. Documentation changes need no app rebuild.
- For terminal behavior, use the relevant [Shell, Codex and Pi checks](docs/agent-checks.md) once, locally or on a disposable Mac in manual CI. Use a private Core and synthetic data. Never touch personal sessions or the personal clipboard. Report failures and untested cases honestly.
- Reuse passing results across commits, version bumps, tags and publication when the tested inputs are unchanged. Run binding tests in nsh-ghostty only. Linux PR checks cover builds and linkage.

## Release

- Publish only on request and only for the requested platforms. Follow [Releasing](docs/releasing.md). Package once and publish the verified bytes. Resume failed uploads from those files. No test reruns, hosted CI wait or temporary QA branch.
- On the Mac with `~/.local/bin/herdrlet-release` installed, use it for macOS GUI and TUI releases from `~/work/herdrlet`. Run `herdrlet-release check` for preflight, `herdrlet-release package BUILD_NUMBER NOTICES_FILE` to sign and notarize both packages, and `herdrlet-release run COMMAND [ARGS...]` for the remaining [release steps](docs/releasing.md#macos). The helper uses the file-based Keychain and supports a locked screen. Reuse the configured credentials without prompting for 1Password or Touch ID. If authentication fails, diagnose with `herdrlet-release check` before considering credential changes.
