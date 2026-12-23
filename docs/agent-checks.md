# Core experience checks

For shared input or rendering changes, run the Shell, Codex and Pi scenario **once**. Choose the local command below or **Herdrlet → Actions → CI → Run workflow** for a disposable Mac with clipboard access. Reuse that result through release. [Rust checks](integration.md#checks) run separately.

## Reproduce on macOS

Use an Apple Silicon Mac with an unlocked GUI session, Xcode command line tools, the repository's Rust toolchain, Python 3, tmux, [Core](https://releases.herdr.dev/) `hc`, `codex` and `pi` on PATH. The [CI setup](../scripts/ci-agent-checks.sh) pins Core 0.1.23, Codex 0.179.0-alpha.5 and Pi 1.10.0. Also check the versions users run when investigating a report. No model account is needed.

```sh
python3 scripts/agent-checks.py
```

The runner builds the standalone TUI and a GUI with a test-only [AppKit driver](../scripts/agent-window.m). Keep its window active. The two clients share one disposable Core, a new HOME, a private tmux server and isolated agent settings. The runner checks the empty catalog before creating terminals. No prompt is sent to a provider.

**The default command leaves the system clipboard alone.** Use `--disposable-desktop` only in a disposable desktop login. It overwrites the pasteboard, which a separate HOME cannot isolate.

### Check a binding candidate

For an unpublished binding, use this **in place of** the command above. On a cold cache, first run `cargo fetch --locked --target aarch64-apple-darwin`.

```sh
python3 scripts/agent-checks.py --binding ../nsh-ghostty
```

Only the temporary manifest gets the offline override. The [binding checks](integration.md#independent-binding-checks) belong to nsh-ghostty. After pushing the binding, update Herdrlet's pin, lockfile and [integration notes](integration.md). Run Herdrlet's Rust checks once against the new pin. Reuse the client result if the candidate and pin have the same code and dependencies.

## Automated coverage

| Owner | Coverage |
| --- | --- |
| nsh-ghostty | Desktop focus, Shift to plain selection, mouse-up beyond the last movement, wide text, wrapping, IME commit, bracketed paste and split OSC 52 writes during redraws. |
| Herdrlet Rust tests | The nested scroll views deliver a complete drag between draws. The regression checks exact press, movement and release bytes. |
| Standalone TUI | Consecutive shell commands, history and Pi scrolling, Codex selection and F2, multiline paste and editing, resize, switching, Shift+F2, F10 and reattachment with both drafts and original processes intact. |
| Mac GUI | Typing, zoom, AppKit marked text and Chinese commit, Shift to plain drag, Find focus, multiline selection in both directions and input routing after a switch. A shell fixture checks that reopening the sidebar restores the visible left edge as well as the PTY grid. |
| Disposable desktop | Exact clipboard contents after shell, Codex and Pi selections. Each copy starts with an unrelated value. GUI paste preserves indentation and the insertion point without duplication or submission. |

## Additional checks for affected features

Only investigate gaps or reported failures. Keep these out of the [release procedure](releasing.md).

- **Selection.** Use the affected CLI version, theme and grid. Compare the failing case in Ghostty, `hc attach`, the Herdr app and Herdrlet on a disposable desktop. Try streaming output, wrapped lines or Pi regular mode when relevant. Codex excludes the right boundary and Pi includes the last cell. Check exact text, including spaces and newlines.
- **Input.** Use a nonempty draft for real Pinyin, [file and image paste](integration.md#agent-input-and-image-paste) or keyboard routing. A click without dragging followed by ⌘C in the GUI must neither interrupt the process nor reuse a selection.
- **iPhone and iPad.** Use the [SSH fixture](integration.md#interactive-restore-2026-12-21). Type `ls`, tap Backspace twice and check `l` then an empty line. Try a recalled command too. Select across a line break and verify copied wide characters and newlines. Check Chinese input and the extra key row. Background the app, resize from another client, then foreground and recover the same draft. Record simulator and device results separately.

For a failure, record the version, environment, steps and expected versus actual behavior. Keep a regression test at the layer that failed.

### Typography

In a disposable shell with at least 24 columns, check both Ayu themes in the native clients and the standalone TUI.

```sh
printf '┌──────────┐\n│0123456789│ A => B != C\n│中文测试  │ ffi -> ==\n│🐈 café   │ 0O 1lI\n└──────────┘\n'
```

The borders should line up. The default embedded font should keep the operators separate. On Apple devices, apply `Menlo 16`, reopen the client and check the saved choice. Reset the font and confirm the original grid returns on the same Core terminal. A GUI font change must leave the TUI grid unchanged. On iPhone and iPad, repeat at the largest Dynamic Type size with the keyboard shown and hidden. Check that the terminal reflows and that Esc, Tab and Paste stay centered inside their keys.
