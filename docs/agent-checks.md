# Core experience checks

Run the suite on **every change** to Herdrlet or its independent [nsh-ghostty binding](https://github.com/minifish-org/nsh-ghostty). Run it again before release. A successful shell test does not establish Codex or Pi behavior. Record separate results for each.

## Reproduce on macOS

Use an Apple Silicon Mac with an unlocked GUI session, Xcode command line tools, the repository's Rust toolchain, Python 3, tmux, [Core](https://releases.herdr.dev/) `hc`, `codex` and `pi` on PATH. The [CI setup](../scripts/ci-agent-checks.sh) pins Core 0.1.23, Codex 0.179.0-alpha.5 and Pi 1.10.0. Also check the versions users run when investigating a report. No model account is needed.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo test --locked --all-features core::live -- --ignored --nocapture
cargo build --locked
cargo build --locked --no-default-features --features tui
python3 scripts/agent-checks.py
```

The last command runs the resolved binding's own tests, builds the standalone TUI and opens a native test window. Keep that window active. A small [AppKit driver](../scripts/agent-window.m) sends events only inside this test binary. It is linked into a separately named binary using a temporary manifest. Production binaries have no driver. The test uses a new HOME, Core socket, private tmux server, agent configuration and working directories. It checks the empty catalog before creating any terminals. The only agent actions are local shell commands, a help screen, editing and selection. No prompt is sent to a provider.

**The default command leaves the system clipboard alone.** It prints NOT RUN for that part. On a fresh disposable Mac login only, append `--disposable-desktop` to run real copy and paste. This overwrites the pasteboard. A separate HOME alone does not isolate the pasteboard. Both repositories run the full version on single-use hosted Macs. Missing tools, a closed window, unexpected agent screens and mismatched results must fail the run.

### Check a binding candidate

Start in Herdrlet. Run the [binding checks](integration.md#independent-binding-checks) in the candidate checkout too. Fetch the locked dependencies before switching to the offline path override.

```sh
cargo fetch --locked --target aarch64-apple-darwin
python3 scripts/agent-checks.py --binding ../nsh-ghostty
```

Only the temporary manifest gets a path override. The runner checks the resolved crate location. Binding CI uses a pinned consumer revision. Update that revision when the consumer checks change. After an authorized binding push, change Herdrlet's Git revision, lockfile and [integration record](integration.md), then repeat without the override. Check both CI runs at their exact commits. A green run for a different revision cannot qualify the release.

## What to verify

The runner also mounts a mouse-tracking terminal inside the two scroll views used for replay. It sends a complete drag between draws and checks the exact bytes. A scroll view can otherwise end the drag at its first movement before the terminal takes focus.

| Surface | Required observations |
| --- | --- |
| Binding | The real NSH desktop pointer path keeps focus. A plain drag replaces the Shift selection and its anchor. A tracking program receives one press, the actual movements and one release at the final cell. Test mouse-up beyond the last movement for both program and local selection. Clicking after a drag clears the old selection. Wide characters, wrapped lines, indentation, IME commit, bracketed paste and split OSC 52 writes survive redraws. |
| Standalone TUI | Type consecutive shell commands without losing the first character. Scroll shell history and Pi's `/hotkeys` up and back. Drag across Codex output using the visible pane coordinates. F2 opens Codex warnings. Escape returns to the draft. Paste mixed Chinese, emoji and a newline once, then edit the last character. Check Core and the visible pane. Resize and switch, exit successfully with F10 and reopen the same addresses, creation times and PIDs with both drafts intact. Shift+F2 creates one new terminal. |
| Mac GUI | Verify typing and zoom. In both agents revise and cancel marked text through AppKit, then commit Chinese once. Shift-drag, then plain-drag a different span. Assert that Find owns focus, drag backwards and verify focus returns to the terminal. Select multiple lines in both directions. The Codex copy prompt survives mouse-up. Switch to Pi and back without crossing drafts. |
| Disposable desktop | Start each copy with an unrelated clipboard value. Check the exact text of a shell selection, Codex's local and program-owned selections, and Pi's automatic copy on release. Paste with ⌘V. Check the insertion point and indentation, then type after switching back to Codex. Both drafts must survive with no duplicate input or submission. A highlight or copy prompt is insufficient. |

### Typography

In a disposable shell with at least 24 columns, check both Ayu themes in the native clients and the standalone TUI.

```sh
printf '┌──────────┐\n│0123456789│ A => B != C\n│中文测试  │ ffi -> ==\n│🐈 café   │ 0O 1lI\n└──────────┘\n'
```

The borders should line up. The default embedded font should keep the operators separate. On Apple devices, apply `Menlo 16`, reopen the client and check the saved choice. Reset the font and confirm the original grid returns on the same Core terminal. A GUI font change must leave the TUI grid unchanged. On iPhone and iPad, repeat at the largest Dynamic Type size with the keyboard shown and hidden. Check that the terminal reflows and that Esc, Tab and Paste stay centered inside their keys.

## Before release

Run `sh scripts/check-release.sh` with GitHub CLI available. It checks for a clean candidate and successful push runs with a passing native agent step for both exact revisions. The distribution packagers run the same check. Repeat these manual checks on the **extracted Mac GUI and TUI** and the **iOS candidate** for the platforms being released. Also repeat the relevant rows on changes to input, focus, rendering, transport, packaging or dependencies.

1. Use a disposable desktop and Core. Compare the same CLI versions, theme and grid in Ghostty, `hc attach`, the Herdr app and Herdrlet. Test both local IPC and an isolated SSH host. Start with shell output, then run `!printf 'SAMPLE 中文文本 END\n    return 42;\nsecond_line_456\n'` in each agent. Try a partial line, both drag directions, a wrapped line, a code block and a draft. Repeat while output is arriving and after it settles. Check the actual text, including spaces and newlines.
2. For a Codex-owned selection drag to the boundary just after the final character. Check that the whole sample is highlighted. Use ⌘C in the GUI and Ctrl+C in the TUI while the copy prompt is visible. Confirm the Shift selection no longer wins after a normal drag. For Pi fullscreen drag to the final character and check the clipboard immediately on release in both clients. Repeat with Pi regular mode and shell selection. Test a click without dragging and ⌘C without a selection in the GUI. No interrupt, unintended input or reuse of a prior selection is acceptable.
3. With a nonempty draft, compose Chinese with Pinyin, edit marked text, cancel, then commit. Only committed text should arrive, once. Test arrows, Backspace, Tab, Escape, Shift+Enter, Ctrl+C, repeated pastes, [file and image paste](integration.md#agent-input-and-image-paste), Find and a change of window focus. In the TUI test F2, Shift+F2 (new terminal) and F10 (exit). Scroll both agents, resize, switch during output and reattach without restarting either process.
4. On iPhone and iPad check touch selection, handles, copy/paste, Chinese input and the extra key row over SSH. Background, change the grid from another client, then foreground and recover the same draft. Record simulator and device results separately. Follow the [SSH fixture instructions](integration.md#interactive-restore-2026-12-21) and [release procedure](releasing.md).

Record commit IDs, CLI versions, OS, transport, grid and artifact hashes alongside PASS, FAIL or NOT RUN per scenario. Include the expected and actual text or bytes for a failure, using synthetic data. Preserve a reproducer in the layer that failed. Block release on any required failure or missing result. Never infer device, remote, provider or approval behavior from these offline CLI checks.
