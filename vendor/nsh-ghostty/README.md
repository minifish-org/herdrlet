# nsh-ghostty

[English](README.md) | [简体中文](README.zh-CN.md)

[![CI](https://github.com/richerfu/nsh-ghostty/actions/workflows/ci.yml/badge.svg)](https://github.com/richerfu/nsh-ghostty/actions/workflows/ci.yml)
[![NSH](https://img.shields.io/badge/NSH-0.7%2B-61afef)](https://nsh.dev)
[![libghostty-vt](https://img.shields.io/badge/libghostty--vt-1.0.1-7aa2f7)](https://ghostty.org)
[![License](https://img.shields.io/badge/license-Apache--2.0-9ece6a)](LICENSE)

`nsh-ghostty` brings Ghostty's official **`libghostty-vt` 1.0.1** terminal emulation engine to [Native Shell (NSH 0.7+)](https://nsh.dev) as a first-class **Rust + TSX `nshm`**. It pairs a multi-pass `wgpu` GPU renderer and NSH Canvas fallback with Color Emoji, OpenType programming ligatures, Kitty Graphics inline images, OSC 133 semantic prompts, and cross-platform surface adapters across desktop, mobile, HarmonyOS, Web, and Mini-Programs.

---

## Highlights

- **First-Class Rust (`RS`) & TSX**: Identical terminal capabilities via `ghostty_terminal()` / `ghostty_provider()` in Rust and `<GhosttyTerminal>` / `<GhosttyProvider>` in TSX.
- **Multi-Pass `wgpu` GPU Pipeline & Canvas Fallback**: Instanced quads with analytic GPU sine-wave curly underlines, a dual-channel `R8Unorm` + `Rgba8Unorm` Color Emoji atlas with `swash` OpenType ligatures and perceptual sRGB blending, 3-layer Z-ordered Kitty Graphics inline images, and optional custom WGSL post-process shaders — alongside NSH's batched Canvas renderer (`renderer?: "auto" | "gpu" | "canvas"`).
- **Complete Modern VT Support**: 16/256/24-bit TrueColor, all 5 underline styles (`4:1`–`4:5`) + SGR 58 underline color, CJK/ZWJ grapheme cluster alignment and resize reflow, Kitty Keyboard Protocol (`CSI > u`), SGR mouse reporting, bracketed paste, focus reporting (mode 1004), DEC 2026 synchronized output, OSC 2/7/8/9/9;4/52 (read & write)/133/777, auto URL & file-path link detection, scrollback search, and CRC-protected binary VT snapshots.
- **Built-In UI Chrome & Runtime Theming**: 8 built-in theme presets plus runtime `customTheme` JSON patches, alongside ready-to-use `<TerminalSearchBar>`, `<TerminalStatusBar>`, `<TerminalTouchBar>`, and `<TerminalContextMenu>` components.
- **Zero-Refactor Drop-In Provider**: Wrap `nsh/base`'s built-in `<Terminal>` in `<GhosttyProvider>` (or use `ghostty_provider()` / `provide_ghostty_emulator()` in Rust) to upgrade existing NSH terminals to `libghostty-vt`.
- **Cross-Platform Surface Adapters**: Unified native `PlatformSurface` handles (macOS, iOS, Windows, Linux, Android), pure-Rust HarmonyOS GPU surface integration via `nsh-platform-harmonyos`'s `register_gpu_surface`, a standalone macOS Metal PTY app (`examples/macos/`), binary `GHFR v2` GPU frame packets + C-ABI, a WebGL 2 renderer for browsers and Mini-Programs, and an official `ghostty-vt.wasm` loader.

---

## Installation

Requires **NSH 0.7.0+**.

```sh
nsh add nsh-ghostty                            # from crates.io
nsh add github:richerfu/nsh-ghostty            # directly from GitHub
nsh add --path ../nsh-ghostty                  # local checkout
```

In a pure Rust NSH app (`Cargo.toml`):

```toml
[dependencies]
nsh-ghostty = "0.1"
# Features:
#   default = ["gpu"]   # wgpu 29 Metal/Vulkan/DX12/GLES + swash ligatures + Color Emoji atlas
#   pty                 # portable-pty non-blocking desktop PTY handle (GhosttyPty)
# nsh-ghostty = { version = "0.1", features = ["pty"] }
# nsh-ghostty = { version = "0.1", default-features = false } # minimal Canvas-only build
```

---

## Quick Start

### 1. `<GhosttyTerminal>` / `ghostty_terminal()`

**TSX:**

```tsx
import { mount, View } from "nsh";
import { createTerminalController, GhosttyTerminal } from "nsh-ghostty";

function App() {
  const controller = createTerminalController({
    theme: "tokyo-night",
    renderer: "auto", // "auto" | "gpu" | "canvas"
    ligatures: true,
    fontSize: 13,
  });

  const socket = new WebSocket("wss://example.com/shell");
  socket.onmessage = (event) => controller.write(String(event.data));

  return (
    <View style={{ flex: 1 }}>
      <GhosttyTerminal
        controller={controller}
        showStatusBar
        showContextMenu
        showTouchBar="auto"
        autoDetectLinks
        clipboardRead
        cursorStyle="block"
        macosOptionAsAlt="left"
        onData={({ data }) => socket.send(data)}
        onResize={({ cols, rows }) =>
          socket.send(JSON.stringify({ type: "resize", cols, rows }))
        }
        onClipboardRead={() => controller.replyClipboardRead("clipboard text")}
        onHyperlinkClick={({ url }) => console.log("Open:", url)}
        style={{ flex: 1 }}
      />
    </View>
  );
}

mount(App);
```

**Rust (`use nsh_ghostty::*;`):**

```rust
use nsh_core::prelude::*;
use nsh_ghostty::*;

#[component]
pub fn NativeTerminalView() -> impl IntoElement {
    let term_ref = component_ref::<GhosttyTerminal>();

    ghostty_terminal()
        .component_ref(&term_ref)
        .theme(TerminalThemeName::TokyoNight)
        .renderer(TerminalRendererMode::Auto)
        .ligatures(true)
        .auto_detect_links(true)
        .scrollback(10_000)
        .cursor_style(GhosttyCursorStyle::Block)
        .on_data(move |data: &SharedString| {
            if let Some(api) = term_ref.api::<GhosttyTerminalApi>() {
                api.write_bytes(data.as_bytes());
            }
        })
        .on_resize(|e: &GhosttyTerminalEvent| {
            if let GhosttyTerminalEvent::Resize(cols, rows) = e {
                let _ = (cols, rows);
            }
        })
        .flex_1()
}
```

### 2. Drop-in `<GhosttyProvider>` / `ghostty_provider()`

**TSX:**

```tsx
import { mount } from "nsh";
import { Terminal, type TerminalRef } from "nsh/base";
import { GhosttyProvider } from "nsh-ghostty";

function App() {
  let term: TerminalRef | undefined;

  return (
    <GhosttyProvider>
      <Terminal
        ref={(r) => {
          term = r;
          term.write("\x1b[1;36mPowered by libghostty-vt!\x1b[0m\r\n");
        }}
        onData={({ data }) => term?.write(data)}
        class="flex-1 bg-card px-3 py-2"
      />
    </GhosttyProvider>
  );
}

mount(App);
```

**Rust:**

```rust
use nsh_core::prelude::*;
use nsh_ghostty::*;

#[component]
pub fn DropInWrapperView() -> impl IntoElement {
    ghostty_provider().child(nsh_base::terminal().flex_1())
}

#[component]
pub fn DropInContextView() -> impl IntoElement {
    provide_ghostty_emulator();
    nsh_base::terminal().flex_1()
}
```

### 3. Headless `GhosttySession`, `GHFR v2` & `ghostty-vt.wasm`

```ts
import {
  createGhosttyWasmSession,
  decodeGpuFramePacket,
  Ghostty,
  GhosttySession,
} from "nsh-ghostty";

console.log(Ghostty.capabilities());

const session = new GhosttySession(80, 24, 5000);
session.setCustomTheme(
  JSON.stringify({ background: "#1b1433", cursor: "#ff7edb" }),
);
session.write(
  "\x1b]133;A\x07$ \x1b]133;B\x07test\r\n\x1b]133;C\x07https://ghostty.org\r\n\x1b]133;D;0\x07",
);

const packet = session.gpuPacket(); // Binary GHFR v2 Uint8Array
const scene = decodeGpuFramePacket(packet);
session.dispose();

// Browser / WebAssembly: load official ghostty-vt.wasm (libghostty-vt 1.0.1 C/WASM ABI)
const wasmSession = await createGhosttyWasmSession("/ghostty-vt.wasm", 80, 24);
wasmSession.write("Hello from WebAssembly!\r\n");
wasmSession.dispose();
```

### 4. Standalone macOS Metal PTY App (`examples/macos/`)

Build and launch a native macOS terminal app backed by a local shell (`GhosttyPty` / `$SHELL`) and Apple Metal (`#[native_components(macos)]` + `PlatformSurface::attach_macos_ns_view`):

```sh
nsh check examples/macos && nsh test examples/macos/App.test.tsx
nsh package examples/macos --target macos
open "examples/macos/.nsh/out/Ghostty NSH.app"
```

---

## Feature Comparison

| Capability                                        | `nsh/base` (`VtEmulator`) | `nsh-ghostty` (`libghostty-vt` 1.0.1)                                                                             |
| ------------------------------------------------- | ------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| 16 / 256 / 24-bit TrueColor                       | Yes                       | Yes                                                                                                               |
| Underline styles (`4:1`–`4:5`) & SGR 58 color     | Single only               | Single, Double, Curly (analytic GPU sine wave), Dotted, Dashed + custom color                                     |
| Color Emoji (`🎨🚀🔥`)                            | Platform text             | Dual-atlas (`R8Unorm` + `Rgba8Unorm` Color Emoji) in GPU + Canvas                                                 |
| OpenType Ligatures (`-> => != ===`)               | No                        | `swash::shape::ShapeContext` with bounded 4096-entry LRU cache                                                    |
| Kitty Graphics Protocol (inline images)           | No                        | 3-layer Z-ordered GPU textures (`BelowBackground` / `BelowText` / `AboveText`) + Canvas + `GHFR v2`               |
| OSC 133 Semantic Prompts                          | No                        | Gutter markers, `jumpToPrevPrompt()`, `jumpToNextPrompt()`, `selectCommandOutput()`                               |
| Auto URL & File-Path Links                        | No                        | Hover underline + Cmd/Ctrl+click for OSC 8, `https://`, `file://`, `path:line:col`                                |
| Custom Runtime Themes & Post-Process Shaders      | Static tokens             | Runtime JSON theme patches (`customTheme`) + custom WGSL fragment shaders (`postProcessShader` / adaptive CRT)    |
| Kitty Keyboard Protocol (`CSI > u`) & SGR Mouse   | No                        | Native `libghostty-vt` key & mouse encoders                                                                       |
| OSC 2 / 7 / 8 / 9 / 9;4 / 52 (Write & Read) / 777 | OSC 0/2 only              | Full typed NSH events + `replyClipboardRead()`                                                                    |
| Synchronized Output (DEC 2026)                    | No                        | Tear-free frame hold & flush                                                                                      |
| Scrollback Search, Scrollbar Drag & Context Menu  | No                        | Full history search, interactive thumb drag, `<TerminalSearchBar>`, `<TerminalContextMenu>`, `<TerminalTouchBar>` |
| Binary VT State Snapshots                         | No                        | CRC-protected `snapshot()` / `restoreSnapshot()`                                                                  |
| Desktop PTY (`GhosttyPty`)                        | No                        | Optional `pty` Cargo feature (`portable-pty` non-blocking reader, showcased in `examples/macos/`)                 |

---

## Multi-Platform Support

| Platform                                 | VT Engine                                                                                               | GPU / Renderer                                                                                                       | Integration                                                                                                     |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| **macOS** (Apple Silicon & Intel)        | `libghostty-vt 1.0.1` (prebuilt XCFramework)                                                            | `wgpu 29` Metal (`Bgra8Unorm` perceptual sRGB) + Canvas                                                              | Unified `PlatformSurface::attach_macos_ns_view` + standalone Metal PTY app ([examples/macos/](examples/macos/)) |
| **iOS**                                  | `libghostty-vt 1.0.1` (prebuilt XCFramework)                                                            | `wgpu 29` Metal (`UiKitWindowHandle`) + Canvas                                                                       | Touch scroll, pinch zoom, `<TerminalTouchBar>`                                                                  |
| **Windows**                              | `libghostty-vt 1.0.1`                                                                                   | `wgpu 29` DX12 / Vulkan (`Win32WindowHandle`) + Canvas                                                               | Optional `pty` feature                                                                                          |
| **Linux**                                | `libghostty-vt 1.0.1`                                                                                   | `wgpu 29` Vulkan (`Wayland` / `Xlib`) + Canvas                                                                       | Optional `pty` feature                                                                                          |
| **Android**                              | `libghostty-vt 1.0.1` (cross-compiled via `scripts/build-libghostty-android.sh` + `GHOSTTY_VT_LIB_DIR`) | `wgpu 29` Vulkan (`AndroidNdkWindowHandle`) + Canvas                                                                 | Touch scroll & `<TerminalTouchBar>`                                                                             |
| **HarmonyOS** (`nsh-platform-harmonyos`) | `libghostty-vt 1.0.1` (cross-compiled via `scripts/build-libghostty-ohos.sh` + `GHOSTTY_VT_LIB_DIR`)    | Pure-Rust `native/src/gpu/ohos_host.rs` (`register_gpu_surface` + `wgpu 29` GLES/Vulkan `XComponent`) + ArkUI Canvas | See [examples/harmonyos/](examples/harmonyos/)                                                                  |
| **Mini-Programs** (WeChat / Alipay)      | Remote `GhosttySession.gpuPacket()` or `ghostty-vt.wasm`                                                | WebGL 2 GPU (`<canvas type="webgl2">`, `GHFR v2`)                                                                    | Ready-to-import demo in [examples/miniprogram/](examples/miniprogram/)                                          |
| **Web (`wasm32`)**                       | Official `ghostty-vt.wasm` (`src/wasm/ghosttyWasm.ts`)                                                  | `WebGL2TerminalRenderer` / NSH Web Canvas                                                                            | Browser WASM + WebGL 2                                                                                          |

See **[docs/platform-extension.md](docs/platform-extension.md)** for HarmonyOS, macOS Metal, Mini-Program, WebGL 2, and custom `nshm` surface integration details.

---

## Architecture

```mermaid
flowchart LR
  VT["GhosttyEngine (libghostty-vt 1.0.1)"] -->|"Arc FrameRow cache + Kitty Graphics + OSC 133"| FRAME["TerminalFrame"]
  FRAME -->|"build_gpu_scene()"| SCENE["GpuScene IR (Quads, GlyphRuns, Images, WGSL)"]
  FRAME -->|"NSH Canvas"| CANVAS["NSH Batched Canvas Painter"]
  SCENE -->|"PlatformSurface"| WGPU["wgpu 29 Renderer (Metal / Vulkan / DX12 / GLES)"]
  SCENE -->|"ohos_host.rs -> register_gpu_surface"| HMOS["HarmonyOS XComponent (wgpu GLES/Vulkan)"]
  SCENE -->|"GHFR v2 binary packet"| MP["WebGL 2 / Mini-Program (src/gpu, examples/miniprogram)"]
  WASM["Official ghostty-vt.wasm (src/wasm/ghosttyWasm.ts)"] --> MP
```

### Project Structure

```text
nsh.json                        nshm manifest ("nsh-ghostty" -> src/index.ts, nsh >=0.7.0)
Cargo.toml                      Rust crate registering #[native_module("nsh-ghostty/native")]
LICENSE / NOTICE / THIRD_PARTY_LICENSES.md
native/src/
  lib.rs                        Crate root re-exports & #[native_module("nsh-ghostty/native")]
  engine.rs                     libghostty-vt 1.0.1 + Arc<FrameRow> cache, Kitty Graphics, OSC 133, auto links, OSC 52
  painter.rs                    Batched NSH Canvas Painter (5 underlines, OSC 133 gutter, hover links, inline images)
  component.rs                  <GhosttyTerminal> / ghostty_terminal() (GPU surface + Canvas, IME, scrollbar drag, touch)
  emulator.rs                   GhosttyEmulator implementing nsh_base::TerminalEmulator + <GhosttyProvider>
  input.rs                      NSH KeyEvent -> Kitty/xterm key encoder + IME SinkText helper
  theme.rs                      8 built-in themes + CustomThemePatch runtime JSON overrides
  session.rs                    GhosttySession, Ghostty (incl. capabilities()), optional GhosttyPty (feature = "pty")
  gpu/                          scene.rs, packet.rs (GHFR v2), registry.rs, shaders.rs, atlas.rs (R8+RGBA8),
                                shaper.rs (swash ligatures), wgpu_renderer.rs, surfaces.rs, ohos_host.rs, cabi.rs
src/
  types.ts / themes.ts          Complete TS types & UI chrome color tokens
  controller.ts                 Reactive TerminalController + createTerminalController()
  GhosttyTerminal.tsx           TSX component binding controller, search, context menu, touch bar & status bar
  TerminalSearchBar.tsx         Theme-matched floating search overlay
  TerminalStatusBar.tsx         Theme-matched status bar (title, pwd, OSC 9;4 progress, bell, grid, renderer)
  TerminalTouchBar.tsx          Mobile accessory keys (ESC, TAB, sticky CTRL, ^C, arrows, scroll top/bottom)
  TerminalContextMenu.tsx       Right-click context menu & action builder
  gpu/                          Zero-copy GHFR v2 decoder, WebGL2TerminalRenderer, MiniProgramTerminalAdapter
  wasm/ghosttyWasm.ts           Official ghostty-vt.wasm loader & GhosttyWasmSession (libghostty-vt 1.0.1 C/WASM ABI)
  index.ts                      Top-level barrel exports
scripts/                        build-libghostty-ohos.sh & build-libghostty-android.sh (Zig 0.17 cross-compile)
docs/platform-extension.md      HarmonyOS, macOS Metal, Mini-Program, WebGL 2 & custom nshm surface integration guide
example/                        Cross-platform TSX showcase app + E2E test suite
examples/rust_terminal.rs       Standalone pure-Rust (RS) example (ghostty_terminal() & ghostty_provider())
examples/macos/                 Standalone macOS Metal PTY app (GhosttyPty + #[native_components(macos)])
examples/harmonyos/             HarmonyOS integration example
examples/miniprogram/           WeChat Mini-Program GHFR v2 WebGL 2 demo
```

---

## API Reference

### `<GhosttyTerminal>` Props

| Prop                                                 | Type                                                      | Default                  | Description                                                                                                                                         |
| ---------------------------------------------------- | --------------------------------------------------------- | ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `controller`                                         | `TerminalController`                                      | —                        | Reactive controller syncing events into signals and forwarding imperative calls.                                                                    |
| `renderer`                                           | `"auto" \| "gpu" \| "canvas"`                             | `"auto"`                 | GPU surface when registered (else Canvas), forced GPU, or forced Canvas.                                                                            |
| `theme`                                              | `TerminalThemeName`                                       | `"auto"`                 | `"auto"`, `"ghostty-dark"`, `"ghostty-light"`, `"tokyo-night"`, `"catppuccin-mocha"`, `"solarized-dark"`, `"solarized-light"`, or `"gruvbox-dark"`. |
| `customTheme`                                        | `string \| CustomThemeConfig \| null`                     | `null`                   | Runtime JSON theme patch overriding background, foreground, cursor, selection, search, or palette entries.                                          |
| `ligatures`                                          | `boolean`                                                 | `true`                   | Enables OpenType programming ligatures (`->`, `=>`, `!=`, `===`) via `swash`.                                                                       |
| `autoDetectLinks`                                    | `boolean`                                                 | `true`                   | Detects and underlines URLs (`https://...`, `file://...`) and `path:line:col` links on hover.                                                       |
| `clipboardRead`                                      | `boolean`                                                 | `false`                  | Allows OSC 52 `?` clipboard read queries (emitting `onClipboardRead`).                                                                              |
| `clipboardWrite`                                     | `boolean`                                                 | `true`                   | Allows OSC 52 clipboard write events (`onClipboardWrite`).                                                                                          |
| `postProcessShader`                                  | `string \| null`                                          | `null`                   | Custom WGSL fragment hook (`fn post_process(uv, color, time) -> vec4<f32>`).                                                                        |
| `showSearchBar`                                      | `boolean`                                                 | `true`                   | Renders `<TerminalSearchBar>` overlay automatically when `controller.searchOpen()` is `true`.                                                       |
| `showStatusBar`                                      | `boolean`                                                 | `false`                  | Renders `<TerminalStatusBar>` footer when `controller` is provided.                                                                                 |
| `showTouchBar`                                       | `boolean \| "auto"`                                       | `false`                  | Renders `<TerminalTouchBar>` mobile accessory bar (`"auto"` enables on touch devices).                                                              |
| `showContextMenu`                                    | `boolean`                                                 | `false`                  | Renders `<TerminalContextMenu>` automatically on right-click when `controller` is provided.                                                         |
| `scrollback`                                         | `number`                                                  | `10000`                  | Maximum scrollback lines retained.                                                                                                                  |
| `fontFamily` / `fontSize` / `lineHeight` / `padding` | `string \| null` / `number`                               | mono / `13` / `18` / `8` | Typography and inner viewport padding.                                                                                                              |
| `cursorStyle` / `cursorBlink`                        | `"block" \| "bar" \| "underline" \| "hollow"` / `boolean` | `"block"` / `false`      | Cursor geometry and 530ms focused blink.                                                                                                            |
| `macosOptionAsAlt` / `mouseReporting`                | `"false" \| "true" \| "left" \| "right"` / `boolean`      | `"false"` / `true`       | Option-as-Alt behavior and VT mouse tracking.                                                                                                       |

### Events

`onData({ data })`, `onResize({ cols, rows })`, `onTitleChange({ title })`, `onPwdChange({ pwd })`, `onBell()`, `onClipboardWrite({ text })`, `onClipboardRead({ location })`, `onNotification({ title, body })`, `onProgress({ state, progress })`, `onSelectionChange({ text })`, `onHyperlinkClick({ url })`, `onContextMenu({ x, y, selection })`.

### `GhosttyTerminalRef` & `TerminalController`

- **Reactive signals (`TerminalController`)**: `title()`, `pwd()`, `size()`, `bellCount()`, `progress()`, `selection()`, `lastNotification()`, `searchOpen()`, `searchQuery()`, `searchMatches()`, `theme()`, `renderer()`, `ligatures()`, `customTheme()`, `postProcessShader()`, `contextMenu()`, `fontSize()`, `lineHeight()`.
- **Imperative methods (`GhosttyTerminalRef` & `TerminalController`)**: `write(data)`, `writeRaw(bytes)` (`writeBytes(bytes)` on controller), `reset()`, `clearScrollback()`, `focus()`, `blur()`, `paste(text)`, `replyClipboardRead(text)`, `scrollLines(delta)`, `scrollToTop()`, `scrollToBottom()`, `search(query)`, `findNext()`, `findPrev()`, `clearSearch()`, `selectAll()`, `clearSelection()`, `selectionText()`, `screenText()`, `text()`, `snapshot()`, `restoreSnapshot(data)`, `gpuPacket()`, `sessionId()`, `rendererBackend()`, `setCustomTheme(json)`, `jumpToPrevPrompt()`, `jumpToNextPrompt()`, `selectCommandOutput(col, row)`, `linkAt(col, row)`.
- **Additional async getters (`GhosttyTerminalRef`)**: `title()`, `pwd()`, `cols()`, `rows()`, `isAlternateScreen()`, `isMouseTracking()`.
- **Controller convenience helpers**: `openSearch()`, `closeSearch()`, `openContextMenu()`, `closeContextMenu()`, `setTheme()`, `setRenderer()`, `setLigatures()`, `setPostProcessShader()`, `setFontSize()`, `zoomIn()`, `zoomOut()`, `resetZoom()`.

---

## Development & Testing

```sh
# Rust unit, export, GPU, headless RS & feature tests
cargo test
cargo test --test gpu -- --nocapture
cargo test --no-default-features
cargo test --features pty
cargo check --examples && cargo run --example rust_terminal

# Formatting, Clippy & crate package manifest check
cargo fmt --all -- --check
cargo fmt --manifest-path examples/macos/native/Cargo.toml --all -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --manifest-path examples/macos/native/Cargo.toml --all-targets -- -D warnings
cargo package --list --allow-dirty

# Multi-platform cross-checks (HarmonyOS & Android link official libghostty-vt 1.0.1 via Zig 0.17)
cargo check --lib --target wasm32-unknown-unknown
./scripts/build-libghostty-ohos.sh
GHOSTTY_VT_LIB_DIR="$(pwd)/target/libghostty-vt-ohos-arm64" cargo check --lib --target aarch64-unknown-linux-ohos
./scripts/build-libghostty-android.sh
GHOSTTY_VT_LIB_DIR="$(pwd)/target/libghostty-vt-android-arm64-v8a" cargo check --lib --target aarch64-linux-android

# NSH 0.7.0 TSX type-checks, headless E2E suites & native macOS app packaging
nsh check example && nsh test example/App.test.tsx
nsh check examples/harmonyos && nsh test examples/harmonyos/App.test.tsx
nsh check examples/macos && nsh test examples/macos/App.test.tsx
nsh package examples/macos --target macos
nsh run example
```

---

## License & Third-Party Attributions

- Licensed under the **[Apache License, Version 2.0](LICENSE)** — see **[NOTICE](NOTICE)**.
- Complete upstream license attributions (Ghostty / `libghostty-vt 1.0.1` MIT, `ghostty-vt` Apache-2.0/MIT, Native Shell `nsh 0.7.0` & `nsh-platform-harmonyos 0.7.0` Apache-2.0, `wgpu`, `swash`, `portable-pty`, etc.) are documented in **[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)**.
