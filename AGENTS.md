# AGENTS.md — herdrlet

## Mission

Build **herdrlet**, an independent, lightweight, native client for Herdr Core (`hc`). Preserve the terminal-first experience of Herdr while using a cross-platform Rust UI stack. A user should be able to start a coding agent on a machine, leave the client, and attach again from another device without interrupting the agent.

Product tagline: **A lightweight native client for Herdr Core.**

The first deliverable is a working macOS proof of concept, not a complete product. Optimize for minimal owned code, correctness, responsiveness, and reuse of upstream components.

## Non-negotiable boundaries

- Use pure Rust for application and UI logic; use NSH's Rust API, not TSX or a JavaScript runtime. Native dependencies such as Zig/C in libghostty are fine.
- Use Herdrlet's independent `minifish-org/nsh-ghostty` binding. Ghostty owns emulation. NSH supplies Canvas and native input on macOS, Linux and iOS, and the cell-based terminal widget in the TUI. Keep the binding limited to adapting those APIs for Herdrlet. Do not write a terminal emulator, renderer, PTY implementation, or local process supervisor.
- Use existing Herdr Core (`hc`) as the only runtime/backend. Do not fork, bundle, patch, replace or reimplement it in the PoC. Do not support the legacy Herdr 1 TUI server.
- Prefer reusing `sheprd-core-client` and any strictly necessary non-GPUI dependencies, subject to actual API, licensing and integration checks. Do not import Sheprd's application UI or terminal emulator.
- Do not build an agent harness, chat/transcript UI, IDE, file browser, Git UI, worktree manager, separate workspace/space manager, or auxiliary terminal panel. Do not introduce a three-column layout.
- Run actual agent CLIs through hc. Do not reimplement Codex, Claude Code, Pi, or their session formats, permissions or tool protocols.
- Closing or detaching herdrlet must not stop an hc terminal or agent. Destructive actions require explicit user intent.
- Keep the client independent and unaffiliated; do not imply official Herdr endorsement.

## Read the upstream sources first

- Herdr Core: https://github.com/herdrdev/herdr-core
- Herdr product reference: https://herdr.dev/
- Sheprd: https://github.com/sheprd-labs/sheprd (inspect `crates/sheprd-core-client` and its dependencies)
- NSH: https://github.com/longbridge/nsh (inspect its Rust examples)
- nsh-ghostty: https://github.com/minifish-org/nsh-ghostty
- Ghostty: https://github.com/ghostty-org/ghostty

Before implementing, inspect the installed `hc` version, `hc --help`, `hc schema`, and the API documentation matching that version. Inspect upstream source and runnable examples at pinned revisions. Do not infer wire formats, frame types, RPC method signatures, feature flags, input semantics, or snapshot behavior from names or this document. Record verified versions, commit SHAs, licenses, API limitations, and build instructions in `README.md` (or a short `docs/integration.md` if necessary).

Verify these integration gates in order:

1. NSH + nsh-ghostty can compile and display a terminal on macOS using pure Rust. Verify external output injection, input callbacks, resize and redraw without creating a local PTY.
2. `sheprd-core-client` can be reused without GPUI, Sheprd's terminal emulator, or application code. Inspect its actual dependency graph and whether raw output and input/control are exposed. Verify license compatibility before copying or vendoring anything. If direct reuse is impractical, implement the smallest transport/client against the published hc protocol; document the reason. Do not fork Sheprd or build a general-purpose SDK unnecessarily.
3. Verify the actual hc attach/re-attach contract: initial state, historical output, ordering, framing, credits/flow control, input, resize, detach, and events. Demonstrate that nsh-ghostty can consume that contract. Never assume that attaching to a stream of fresh bytes alone restores an existing terminal screen.
4. Verify `hc connect` over local stdio and SSH. For remote SSH, run the documented `hc connect` command without requesting a remote PTY; keep diagnostics separate from protocol stdout. Reuse a secure existing transport implementation.

If a gate fails, isolate the missing upstream capability and document a reproducible test. Prefer a focused upstream PR/proposal over inventing a parallel stack. Do not silently change the architecture, claim success using a fake backend, or mask missing integration with an unrelated terminal widget.

## Architecture

```text
macOS / Linux desktop or TUI (NSH)         future: iOS / Android
        |
        +-- app state: connection, terminal list, selection, status
        |
        +-- terminal view (nsh-ghostty / libghostty-vt)
                  | output / input / resize
                  v
            thin terminal adapter
                  |
            hc client (prefer sheprd-core-client)
                  |
            local IPC or hc connect over stdio / SSH
                  |
            herdr-core (hc), on the execution host
                  |
            persistent terminals / coding agents / files
```

The execution host owns processes, PTYs, terminal identities and reported agent status. herdrlet owns presentation state and its connection; client-local terminal emulation is a view of the attached stream, not a replacement runtime. Core and client may run on the same machine or on separate machines. Remote agents and their working directories stay on the execution host. Do not create a new server or web gateway for the PoC.

Keep one application crate initially. Suggested modules (adjust names to fit actual upstream APIs):

```text
src/
  main.rs
  app.rs
  hc/             # narrow client and transport boundary
  terminal/       # external stream / input / resize adapter
  state.rs        # small deterministic UI state and reducer
  ui/             # NSH views and platform interactions
```

Keep platform-specific details at the edge. Do not introduce abstractions for hypothetical clients, a plugin system, a database, a custom RPC protocol, or a Cargo workspace until needed. Use bounded queues, structured errors, cancellation and explicit ownership. Network and stream processing must not block the UI thread.

## Minimal product and UX

Use Herdr as the interaction reference, not an IDE layout. Build a minimal terminal-first surface with a compact way to select existing hc terminals/agents (a simple list, switcher or overlay) and a single active native terminal view. Keep controls sparse: connection, select, attach/detach, and a small way to start a terminal/agent if needed. Show reported agent state when hc provides it; otherwise display unknown/no status. Do not guess status by parsing screen text. No additional workspace or space model, no independent shell panel, no browser or chat pane.

Prefer keyboard-first desktop interaction, with an unobtrusive connection/error indicator. Support focus, selection/copy/paste, terminal key forwarding, resize and standard IME behavior through upstream APIs. The user's terminal is the main surface. Mobile layout and touch controls are later work; do not make desktop interaction worse to anticipate them.

## Implementation sequence

### P0 — Prove the integration

- Initialize the Rust project; pin known-good dependency revisions and commit `Cargo.lock`.
- Compile an NSH window with a real `nsh-ghostty` view in external-stream mode (no local PTY).
- Connect to an existing local hc using the documented protocol; list terminals and attach to one.
- Forward real terminal output into the widget and user input/resize back to hc. Respect Core's shared-input contract and send input only to the current attachment.
- Reuse upstream stream reconstruction and flow-control logic whenever possible. Handle split frames, ordering, credits, bounded buffering, terminal-generated responses and detach correctly. Avoid duplicating terminal-generated replies already handled by hc.
- Demonstrate attach to an already-running terminal and re-attach after disconnect. Reconstruct the screen exactly as the documented protocol permits, without blindly appending stale bytes. Mark a missing capability as a blocker.

### P1 — Usable macOS PoC

- Add a compact terminal/agent switcher, active terminal view, connection state, and reported status/event updates. Reconcile snapshots and events on reconnect; prevent stale streams from modifying the new attachment.
- Support connection to a local core and to a user-configured SSH host running hc. Prefer the user's existing OpenSSH configuration/agent on desktop, with host-key verification and no insecure defaults. Do not store passwords/private keys or auto-install/update hc.
- Add a minimal launch action using a verified hc API or documented CLI path, with user-specified command and working directory on the execution host. Avoid unsafe shell interpolation. No agent-specific harness.
- Detach on window close, keep agents alive, reconnect safely, and expose a useful error if authentication, protocol negotiation, remote executable or transport fails. Never stop/restart a user's existing core to fix the client.
- Provide short build/run instructions and a reproducible demo. No artificial backend in the actual app.

### P2 — Linux desktop and TUI

Share the connection model, attachment lifecycle, and Ghostty emulation with macOS. Use NSH's GTK and ratatui backends. Build and exercise both clients with isolated Herdr Core sessions on Linux. The TUI must build without GTK and preserve normal shell keys.

### Later — Mobile

Evaluate NSH's actual iOS/Android backend and nsh-ghostty support and implement a mobile SSH transport if needed. Preserve host verification, safe credential storage and reconnect semantics. Do not claim support for a platform that has not been built and tested. Web and Windows clients are outside this project's scope.

## Verification and acceptance criteria

Use a dedicated disposable hc session/terminal or an explicitly selected test host. Do not write to, kill, or resize unrelated user terminals during automated tests. If a live test requires credentials, installed agents, or a GUI that is unavailable, report it as **NOT RUN**, not passed. Provide actual commands/results and a manual test recipe for anything requiring a human.

### Required on every change and before every release

- Follow [Core experience checks](docs/agent-checks.md) for **Codex and Pi separately**, with a plain shell as the control. Run the locked Rust checks, the pinned binding's own tests and `python3 scripts/agent-checks.py` on macOS. This includes dependency upgrades, packaging, documentation and test changes. Verify both repositories' CI at the exact revisions. A shell check alone cannot establish agent behavior.
- Exercise the native Mac GUI and standalone TUI. Verify real input bytes, focus, both drag directions, Shift then ordinary drag, Find, wrapping, mixed Chinese and code, one unsubmitted paste, scrolling, resize, switching and reattach. Preserve F2 pass-through, Shift+F2 for a new terminal and F10 to exit. For every regression, add a failing case at the responsible layer and verify it against the fix.
- Test TUI mouse reports in one frame as well as across frames. Keep the nested scroll views in the regression test and check every movement and the final release cell against the candidate binding.
- Keep binding tests and requirements in the root `AGENTS.md` of [nsh-ghostty](https://github.com/minifish-org/nsh-ghostty/blob/main/AGENTS.md) as well. Test a local binding candidate in Herdrlet, then repeat on the exact Git pin and lockfile. Never edit a Cargo cached checkout or the upstream NSH project to make a test pass.
- Use a private Core and synthetic data. Never touch a personal clipboard. Run exact system copy/paste checks on a disposable desktop. Report versions, revisions, commands and PASS / FAIL / NOT RUN for each client and agent. A copy prompt or highlight alone is insufficient.
- Before tagging, signing, uploading or publishing, run `sh scripts/check-release.sh` and the [release matrix](docs/agent-checks.md#before-release), including the actual artifacts, SSH, IME and applicable iPhone/iPad checks. A failed or missing required check blocks release. A passing check never authorizes publication.
- On the Mac with `~/.local/bin/herdrlet-release` installed, use it for macOS GUI and TUI releases from `~/work/herdrlet`. Run `herdrlet-release check` for preflight, `herdrlet-release package BUILD_NUMBER NOTICES_FILE` to sign and notarize both packages, and `herdrlet-release run COMMAND [ARGS...]` for the remaining [release steps](docs/releasing.md#macos). The helper uses the file-based Keychain and supports a locked screen. Reuse the configured credentials without prompting for 1Password or Touch ID. If authentication fails, diagnose with `herdrlet-release check` before considering credential changes.

| ID | Required behavior | Acceptance evidence |
| --- | --- | --- |
| A1 | Real macOS build | `cargo build --locked` succeeds; `cargo run --locked` launches the native window. Document any platform prerequisites. |
| A2 | Real local hc | Create a disposable terminal via documented hc commands, list it in herdrlet, attach, run a command and observe expected output. No duplicate local PTY. |
| A3 | Terminal fidelity | Test ANSI colors, cursor motion, alternate screen (e.g. `vim`/`less`), resize, wide Unicode, Chinese input, emoji, clipboard and selection. Compare behavior with `hc attach` under the same terminal geometry. Record unsupported features separately, including Kitty graphics. |
| A4 | Real coding agents | Launch or attach to installed Codex, Claude Code and Pi sessions and exercise interactive input, streaming output, and a normal approval/selection flow where applicable. Report each separately; never run unsafe commands or require paid calls merely to pass. |
| A5 | Persistence | Start a disposable long-lived process on hc, record terminal ID and a monotonic output marker, close herdrlet, confirm via hc that the process continues, reopen and attach to the same ID. No process restart or duplicate terminal. |
| A6 | Screen recovery | Attach to a populated screen and an alternate-screen program, disconnect, let output change, reconnect. Confirm current screen, cursor, and subsequent output match the reference client within the protocol's documented guarantees. |
| A7 | Remote | With an explicitly configured SSH test host, attach to a remote hc terminal, send input and verify output and host-local working directory. Disconnect/reconnect without stopping the process. Verify bad host/authentication failures are surfaced. |
| A8 | Responsiveness | Run a reproducible high-output fixture while typing and switching terminals. UI remains responsive; queues are bounded and no permanent growth occurs after repeated attach/detach. Record hardware, workload, latency, CPU and memory if measurable; no fabricated FPS or performance claims. |
| A9 | Safety | Closing/switching the client never calls kill/stop. A stale attachment cannot send input or resize. Failed connections and stale events do not alter a different terminal. |
| A10 | Quality gates | `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` pass for supported targets, or document concrete upstream/environment blockers. |

For the first runnable checkpoint, complete A1, A2 and A5, then A3/A6. Continue to P1 and remote verification; do not block the initial local demo on optional agent installations or unavailable SSH credentials. A complete PoC is not declared until required live tests have been run or their unverified status is explicitly reported.

## Engineering methodology

- **Prefer simple invariants:** stable terminal identity, one current attach generation, ordered output within a stream, no stale-event mutation, bounded memory, no implicit process termination.
- **Unit and property tests:** deterministic connection/attachment state transitions, stale-event rejection, framing only if owned by us, queue/backpressure, and cleanup. Reuse upstream tests for upstream behavior.
- **Integration/E2E:** test against a real hc and NSH widget; use a deterministic shell fixture. Keep fixtures isolated from real sessions. Mock tests are useful but not evidence of live interoperability.
- **Differential testing:** compare screen/input behavior to the documented hc reference attachment and, where relevant, the binding tests and upstream Ghostty fixtures. Test terminal dimensions and protocol behavior consistently.
- **Formal methods, selectively:** if reconnection/ownership becomes complex, model the attachment state machine in TLA+ and check safety/liveness properties before expanding concurrency. Use Lean only for a specific nontrivial invariant or algorithm with clear benefit; do not add formal tooling as ceremony for this thin client.
- **Performance:** measure before optimizing. Compare equivalent workloads, versions and window sizes to reference clients. Never infer a performance win from the UI framework alone.
- Keep changes small and maintainable. Preserve existing work; avoid unrelated refactors and generated-code churn. Minimize dependencies; record licenses and pinned revisions. No unsolicited network telemetry.

## Working agreement for coding agents

Start by reading the sources and verifying gates, then create a minimal real vertical slice. Implement it, build it, and run the tests available in the environment. Do not stop at a proposal or static UI mockup. Do not add unrequested features. If an upstream interface is missing, first seek the smallest supported integration path and record the blocker rather than quietly substituting a different architecture.

At the end of each milestone report: what works, exact commands to reproduce, versions pinned, tests passed/failed/not run, known blockers, and the smallest next step. Keep this file authoritative for scope; update it only when the user agrees to a material architectural change.
