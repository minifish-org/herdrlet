#[cfg(target_os = "macos")]
pub(crate) mod clipboard;

use std::{
    cell::RefCell,
    io::{self, IsTerminal},
    rc::Rc,
    time::Duration,
};

use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use nsh_core::{geometry::px, platform::ColorScheme};
use nsh_platform_tui::{
    App, AppOptions, AppView, CellSize, ColorDepth, Input, Modifiers, MouseButton, MouseInput,
    MouseKind, Root, RunEvent, run_app,
};
use ratatui_core::terminal::Terminal;
use ratatui_crossterm::CrosstermBackend;
use terminal_colorsaurus::{QueryOptions, ThemeMode, color_palette};

pub(crate) const CELL_WIDTH: f32 = 8.0;

pub(crate) fn run() -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other(format!(
            "{} TUI requires an interactive terminal",
            crate::APP_NAME
        )));
    }

    let mut options = AppOptions::default();
    if std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
        options.capabilities.colors = ColorDepth::Monochrome;
    }
    #[cfg(target_os = "macos")]
    {
        options.clipboard = Some(std::sync::Arc::new(clipboard::MacClipboard));
    }
    // One Ghostty row maps to one row in the outer terminal.
    options.cells =
        CellSize::new(px(CELL_WIDTH), px(crate::ui::LINE_HEIGHT)).map_err(io::Error::other)?;
    // Give NSH the outer terminal palette so its selection bands fit the theme.
    let mut query = QueryOptions::default();
    query.timeout = Duration::from_millis(100);
    if let Ok(palette) = color_palette(query) {
        options.capabilities.background = match palette.theme_mode() {
            ThemeMode::Light => ColorScheme::Light,
            ThemeMode::Dark => ColorScheme::Dark,
        };
        options.capabilities.background_color = Some(palette.background.scale_to_8bit().into());
        options.capabilities.foreground_color = Some(palette.foreground.scale_to_8bit().into());
    }
    let mut view = AppView::new(options);
    let failure = Rc::new(RefCell::new(None));
    let reported = failure.clone();
    view.on_app_error(move |error| *reported.borrow_mut() = Some(error.to_string()));
    view.load(App::Rust(Root::of::<crate::ui::App>()))?;

    let _session = Session::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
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
        )?;
        Ok(session)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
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
    let input = match event::read()? {
        Event::Resize(..) => return Ok(RunEvent::Redraw),
        Event::FocusGained => Input::Focus(true),
        Event::FocusLost => Input::Focus(false),
        Event::Paste(text) => Input::Paste(text),
        Event::Key(key) => {
            if key.code == KeyCode::F(10) && key.modifiers.is_empty() {
                return Ok(RunEvent::Exit);
            }
            let Some(name) = key_name(key.code) else {
                return Ok(RunEvent::Idle);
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
    Ok(RunEvent::Input(input))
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
