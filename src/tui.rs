#[cfg(target_os = "macos")]
pub(crate) mod clipboard;

use std::{
    cell::RefCell,
    io::{self, IsTerminal, Write},
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        KeyboardEnhancementFlags, MouseEventKind, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use nsh_core::{geometry::px, platform::ColorScheme};
use nsh_ghostty::{LINE_HEIGHT, TUI_CELL_WIDTH};
use nsh_platform_tui::{
    App, AppOptions, CellSize, ColorDepth, Input, Modifiers, MouseButton, MouseInput, MouseKind,
    RunEvent, run_app,
};
use ratatui_core::terminal::Terminal;
use ratatui_crossterm::CrosstermBackend;
use terminal_colorsaurus::{QueryOptions, ThemeMode, color_palette};

// In reduced color modes the outer terminal owns the default colors.
static OUTER_COLORS: OnceLock<(u32, u32)> = OnceLock::new();
static FOCUSED: AtomicBool = AtomicBool::new(true);

pub(crate) fn focused() -> bool {
    FOCUSED.load(Ordering::Relaxed)
}

pub(crate) fn bell() {
    // Notify the outer terminal. Never send BEL to the attached program.
    let mut out = io::stdout().lock();
    let _ = out.write_all(b"\x07").and_then(|()| out.flush());
}

pub(crate) fn display(dark: bool) -> crate::core::Display {
    let cell = crossterm::terminal::window_size().ok().and_then(|s| {
        let w = u32::from(s.width).checked_div(u32::from(s.columns))?;
        let h = u32::from(s.height).checked_div(u32::from(s.rows))?;
        (w > 0 && h > 0).then_some([w, h])
    });
    let mut display = crate::ui::palette::display(dark, cell);
    if let Some(&(fg, bg)) = OUTER_COLORS.get() {
        display.fg = fg;
        display.bg = bg;
        display.cursor = fg;
    }
    display
}

fn color_depth(term: &str, colorterm: &str, no_color: bool) -> ColorDepth {
    if no_color || term == "dumb" || term.ends_with("-mono") {
        ColorDepth::Monochrome
    } else if colorterm.eq_ignore_ascii_case("truecolor")
        || colorterm.eq_ignore_ascii_case("24bit")
        || term.contains("direct")
        || term.ends_with("-truecolor")
        || matches!(term, "xterm-ghostty" | "xterm-kitty")
    {
        ColorDepth::TrueColor
    } else if term.contains("256color") {
        ColorDepth::Ansi256
    } else {
        ColorDepth::Ansi16
    }
}

pub(crate) fn run() -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other(format!(
            "{} TUI requires an interactive terminal",
            crate::APP_NAME
        )));
    }

    let mut options = AppOptions::default();
    let depth = color_depth(
        &std::env::var("TERM").unwrap_or_default(),
        &std::env::var("COLORTERM").unwrap_or_default(),
        std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()),
    );
    options.capabilities.colors = depth;
    #[cfg(target_os = "macos")]
    {
        options.clipboard = Some(std::sync::Arc::new(clipboard::MacClipboard));
    }
    // One Ghostty row maps to one row in the outer terminal.
    options.cells = CellSize::new(px(TUI_CELL_WIDTH), px(LINE_HEIGHT)).map_err(io::Error::other)?;
    // Query the terminal once, before crossterm takes ownership of input.
    let mut query = QueryOptions::default();
    query.timeout = Duration::from_millis(100);
    if let Ok(palette) = color_palette(query) {
        options.capabilities.background = match palette.theme_mode() {
            ThemeMode::Light => ColorScheme::Light,
            ThemeMode::Dark => ColorScheme::Dark,
        };
        if depth != ColorDepth::TrueColor {
            let fg = palette.foreground.scale_to_8bit();
            let bg = palette.background.scale_to_8bit();
            let rgb = |(r, g, b)| u32::from_be_bytes([0, r, g, b]);
            let _ = OUTER_COLORS.set((rgb(fg), rgb(bg)));
            options.capabilities.background_color = Some(bg.into());
            options.capabilities.foreground_color = Some(fg.into());
        }
    } else if let Ok(colors) = std::env::var("COLORFGBG")
        && let Some("7" | "15") = colors.rsplit(';').next()
    {
        options.capabilities.background = ColorScheme::Light;
    }
    let (mut view, backend) =
        crate::ui::palette::tui::app_view(options, CrosstermBackend::new(io::stdout()))?;
    let failure = Rc::new(RefCell::new(None));
    let reported = failure.clone();
    view.on_app_error(move |error| *reported.borrow_mut() = Some(error.to_string()));
    view.load(App::Rust(crate::ui::root()))?;

    let _session = Session::enter()?;
    let mut terminal = Terminal::new(backend)?;
    run_app(&mut terminal, &mut view, |timeout| {
        if failure.borrow().is_some() {
            return Ok(RunEvent::Exit);
        }
        poll(timeout)
    })?;
    match failure.take() {
        Some(error) => Err(io::Error::other(error)),
        None => Ok(()),
    }
}

struct Session;

impl Session {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let session = Self;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            Hide,
            EnableMouseCapture,
            EnableFocusChange,
            EnableBracketedPaste,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES),
        )?;
        Ok(session)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            PopKeyboardEnhancementFlags,
            DisableBracketedPaste,
            DisableFocusChange,
            DisableMouseCapture,
            LeaveAlternateScreen,
            Show,
        );
        let _ = disable_raw_mode();
    }
}

fn poll(timeout: Duration) -> io::Result<RunEvent> {
    if !event::poll(timeout)? {
        return Ok(RunEvent::Idle);
    }
    Ok(route(event::read()?))
}

pub(crate) fn route(event: Event) -> RunEvent {
    let input = match event {
        Event::Resize(..) => return RunEvent::Redraw,
        event @ (Event::FocusGained | Event::FocusLost) => {
            // This is the outer terminal's focus. NSH's Input::Focus(false)
            // clears the inner field and does not restore it on focus gain.
            FOCUSED.store(event == Event::FocusGained, Ordering::Relaxed);
            return RunEvent::Redraw;
        }
        _ if !focused() => return RunEvent::Idle,
        Event::Paste(text) => Input::Paste(text),
        Event::Key(key) => {
            if key.code == KeyCode::F(10) && key.modifiers.is_empty() {
                return RunEvent::Exit;
            }
            let Some(name) = key_name(key.code) else {
                return RunEvent::Idle;
            };
            let mut modifiers = modifiers(key.modifiers);
            if key.code == KeyCode::BackTab {
                modifiers.shift = true;
            }
            match key.kind {
                KeyEventKind::Repeat => Input::KeyRepeat {
                    key: name,
                    modifiers,
                },
                KeyEventKind::Press | KeyEventKind::Release => Input::Key {
                    key: name,
                    modifiers,
                    release: key.kind == KeyEventKind::Release,
                },
            }
        }
        Event::Mouse(mouse) => {
            let mut input = MouseInput::default();
            input.column = mouse.column;
            input.row = mouse.row;
            input.modifiers = modifiers(mouse.modifiers);
            input.kind = match mouse.kind {
                MouseEventKind::Down(button) => MouseKind::Down(mouse_button(button)),
                MouseEventKind::Up(button) => MouseKind::Up(mouse_button(button)),
                MouseEventKind::Drag(_) | MouseEventKind::Moved => MouseKind::Move,
                MouseEventKind::ScrollUp => MouseKind::Wheel { x: 0, y: -1 },
                MouseEventKind::ScrollDown => MouseKind::Wheel { x: 0, y: 1 },
                MouseEventKind::ScrollLeft => MouseKind::Wheel { x: -1, y: 0 },
                MouseEventKind::ScrollRight => MouseKind::Wheel { x: 1, y: 0 },
            };
            Input::Mouse(input)
        }
    };
    RunEvent::Input(input)
}

fn modifiers(keys: KeyModifiers) -> Modifiers {
    Modifiers {
        ctrl: keys.contains(KeyModifiers::CONTROL),
        alt: keys.contains(KeyModifiers::ALT),
        shift: keys.contains(KeyModifiers::SHIFT),
        cmd: keys.intersects(KeyModifiers::SUPER | KeyModifiers::META),
        alt_graph: false,
    }
}

fn mouse_button(button: event::MouseButton) -> MouseButton {
    match button {
        event::MouseButton::Left => MouseButton::Left,
        event::MouseButton::Right => MouseButton::Right,
        event::MouseButton::Middle => MouseButton::Middle,
    }
}

fn key_name(code: KeyCode) -> Option<String> {
    let name = match code {
        KeyCode::Char(character) => return Some(character.to_string()),
        KeyCode::F(number) => return Some(format!("F{number}")),
        KeyCode::Enter => "Enter",
        KeyCode::Esc => "Escape",
        KeyCode::Tab | KeyCode::BackTab => "Tab",
        KeyCode::Backspace => "Backspace",
        KeyCode::Delete => "Delete",
        KeyCode::Insert => "Insert",
        KeyCode::Home => "Home",
        KeyCode::End => "End",
        KeyCode::PageUp => "PageUp",
        KeyCode::PageDown => "PageDown",
        KeyCode::Left => "ArrowLeft",
        KeyCode::Right => "ArrowRight",
        KeyCode::Up => "ArrowUp",
        KeyCode::Down => "ArrowDown",
        KeyCode::Menu => "ContextMenu",
        _ => return None,
    };
    Some(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{AppOptions, CellSize, LINE_HEIGHT, TUI_CELL_WIDTH};
    use nsh_core::prelude::*;
    use nsh_ghostty::{
        GhosttyTerminal, GhosttyTerminalApi, GhosttyTerminalEvent, TUI_SCROLLBAR_COLS,
        ghostty_terminal,
    };
    use nsh_platform_tui::{App, AppView, Root};
    use ratatui_core::{backend::TestBackend, terminal::Terminal};
    use std::time::{Duration, Instant};

    const ROW: &str = "ROW 32 xxxxxxxxxxxxxxxxxxxxxxxx!";

    #[test]
    fn respect_the_outer_terminals_color_depth() {
        use super::{ColorDepth::*, color_depth};
        assert_eq!(color_depth("xterm-256color", "truecolor", true), Monochrome);
        assert_eq!(color_depth("dumb", "truecolor", false), Monochrome);
        assert_eq!(color_depth("xterm", "", false), Ansi16);
        assert_eq!(color_depth("screen-256color", "", false), Ansi256);
        assert_eq!(color_depth("tmux-256color", "24bit", false), TrueColor);
        assert_eq!(color_depth("xterm-direct", "", false), TrueColor);
        assert_eq!(color_depth("xterm-256color", "TrueColor", false), TrueColor);
    }

    #[component]
    fn FullRow() -> impl IntoElement {
        let terminal = component_ref::<GhosttyTerminal>();
        ghostty_terminal()
            .tui(true)
            .component_ref(&terminal)
            .w_full()
            .h_full()
            .on_resize(move |event: &GhosttyTerminalEvent| {
                if let GhosttyTerminalEvent::Resize(cols, _) = event {
                    let api = terminal.api::<GhosttyTerminalApi>().unwrap();
                    api.write_bytes(&b"history\r\n".repeat(40));
                    api.write_bytes(format!("\x1b[2J\x1b[H{ROW}\r\nnext {cols}").as_bytes());
                }
            })
    }

    #[test]
    fn scrollbar_leaves_the_last_column_and_next_row_intact() {
        let mut options = AppOptions::default();
        options.cells = CellSize::new(px(TUI_CELL_WIDTH), px(LINE_HEIGHT)).unwrap();
        let mut app = AppView::new(options);
        app.load(App::Rust(Root::of::<FullRow>())).unwrap();
        let width = ROW.len() as u16 + TUI_SCROLLBAR_COLS;
        let mut terminal = Terminal::new(TestBackend::new(width, 8)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.draw_terminal(&mut terminal).unwrap();
            let buffer = terminal.backend().buffer();
            let row = |y: u16| {
                (0..width - 1)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            if row(1).starts_with("next") {
                assert_eq!(row(0), ROW);
                assert_eq!(row(1).trim_end(), "next 32");
                return;
            }
            assert!(Instant::now() < deadline, "{buffer:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn tui_drag_in_a_single_frame_reaches_the_program_inside_scroll_views() {
        use nsh_platform_tui::{Input, MouseButton::Left, MouseInput, MouseKind::*};
        use std::sync::Mutex;

        static INPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

        #[component]
        fn TrackingPane() -> impl IntoElement {
            let terminal = component_ref::<GhosttyTerminal>();
            // Like the main pane, this can scroll a replay larger than the window.
            scroll().horizontal().h_full().child(
                scroll().w(px(320.)).h(px(144.)).child(
                    ghostty_terminal()
                        .tui(true)
                        .component_ref(&terminal)
                        .w(px(320.))
                        .h(px(144.))
                        .on_resize(move |_: &GhosttyTerminalEvent| {
                            terminal
                                .api::<GhosttyTerminalApi>()
                                .unwrap()
                                .write_bytes(b"\x1b[?1002h\x1b[?1006hREADY");
                        })
                        .on_input(|bytes: &Vec<u8>| INPUT.lock().unwrap().extend(bytes)),
                ),
            )
        }

        let mut options = AppOptions::default();
        options.cells = CellSize::new(px(TUI_CELL_WIDTH), px(LINE_HEIGHT)).unwrap();
        let mut app = AppView::new(options);
        app.load(App::Rust(Root::of::<TrackingPane>())).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(40, 8)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.draw_terminal(&mut terminal).unwrap();
            if terminal.backend().buffer()[(0, 0)].symbol() == "R" {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{:?}",
                terminal.backend().buffer()
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        // All four reports can arrive before the next draw acknowledges the press.
        for (kind, column) in [(Down(Left), 19), (Move, 11), (Move, 4), (Up(Left), 3)] {
            let mut event = MouseInput::default();
            event.kind = kind;
            event.column = column;
            app.handle(Input::Mouse(event));
        }
        loop {
            app.draw_terminal(&mut terminal).unwrap();
            let input = INPUT.lock().unwrap().clone();
            if input.ends_with(b"m") || Instant::now() > deadline {
                assert_eq!(
                    String::from_utf8(input).unwrap(),
                    "\x1b[<0;20;1M\x1b[<32;12;1M\x1b[<32;5;1M\x1b[<0;4;1m"
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
