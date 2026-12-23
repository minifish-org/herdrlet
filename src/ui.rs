mod activity;
mod alerts;
mod connection;
#[cfg(feature = "mobile")]
mod mobile;
pub(crate) mod palette;
mod paste;
mod recovery;
mod sidebar;
mod terminal_tools;
mod typography;

use std::{
    collections::{BTreeMap, HashSet},
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

use nsh_core::{
    desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::{
        AnyElement,
        desktop::{OpenChange, quit, title_bar, window as app_window, window_state},
    },
    keymap::{OverFocused, When},
    platform::{Idiom, Lifecycle},
    prelude::*,
};
use nsh_ghostty::{
    CellMetrics, GhosttyTerminal, GhosttyTerminalApi, GhosttyTerminalEvent, LINE_HEIGHT,
    TUI_SCROLLBAR_COLS, ghostty_terminal,
};
use tokio::{runtime::Handle, sync::oneshot};

use self::{
    connection::ConnectionSetup,
    palette as colors,
    sidebar::terminal_sidebar,
    typography::{Font, TerminalFont, Typography},
};

use crate::{
    Frontend,
    core::{
        AttachRequest, Attachment, Display, Grid, Label, Listing, Terminal, ViewerCommand,
        ViewerEvent, start_shell,
    },
    hosts::{DesktopPreferences, Host, Hosts, TerminalTarget},
    wire::Endpoint,
};

// Leave room for 80 columns at the default terminal size with the sidebar open.
pub(super) const DEFAULT_WINDOW_WIDTH: f32 = 924.0;
const DEFAULT_SIDEBAR_WIDTH: f32 = 228.0;
const MIN_SIDEBAR_WIDTH: f32 = 168.0;
const MIN_TERMINAL_WIDTH: f32 = 240.0;
const SIDEBAR_BORDER_WIDTH: f32 = 1.0;
const SIDEBAR_BUTTON_WIDTH: f32 = 28.0;
const SIDEBAR_RIGHT_INSET: f32 = 10.0;
const TITLE_BAR_HEIGHT: f32 = 36.0;
const UPDATE_PERIOD: Duration = Duration::from_millis(12);
const GRID_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_INPUT_BYTES: usize = 256 * 1024;

struct Settings {
    runtime: Handle,
    endpoint: Option<Endpoint>,
    frontend: Frontend,
    saved: Hosts,
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

pub fn configure(runtime: Handle, endpoint: Option<Endpoint>, frontend: Frontend) {
    let _ = SETTINGS.set(Settings {
        runtime,
        endpoint,
        frontend,
        saved: Hosts::load().unwrap_or_default(),
    });
}

fn settings() -> &'static Settings {
    SETTINGS
        .get()
        .expect("configured before creating the window")
}

pub(crate) fn root() -> nsh_core::element::Root {
    let root = nsh_core::element::Root::of::<App>().appearance(settings().saved.appearance);
    typography::root(root, colors::tokens(), settings().frontend.is_tui())
}

#[component]
pub fn App() -> impl IntoElement {
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    if !settings().frontend.is_tui() {
        effect(|| {
            // Apply the initial size even when the window opens in the
            // background, then recheck it on app lifecycle changes.
            let _ = lifecycle();
            let scale = crate::desktop::preferred_font_scale();
            set_font_scale((scale != 1.).then_some(scale));
        });
    }
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    if !settings().frontend.is_tui() && crate::desktop::update_assets().is_some() {
        use nsh_core::runtime::{UpdatePromptOptions, prompt_for_update};
        spawn(prompt_for_update(
            UpdatePromptOptions::default().quiet(true),
        ));
    }
    if settings().frontend.is_mobile() {
        return client_window().into_element();
    }
    let mut bar = TitleBarOptions::default();
    bar.style = TitleBarStyle::Hidden;
    bar.height = Some(px(TITLE_BAR_HEIGHT));
    let mut attributes = WindowAttributes::default();
    attributes.title_bar = Some(bar);
    app_window()
        .id("main")
        .title(crate::APP_NAME)
        .attributes(attributes)
        .default_size(Size::new(px(DEFAULT_WINDOW_WIDTH), px(652.0)))
        .on_open_change(|change: &OpenChange| {
            if !change.open {
                quit();
            }
        })
        .content(client_window)
        .into_element()
}

struct Viewer {
    attachment: Attachment,
    upload: Option<paste::Upload>,
    grid_wait: Option<(Grid, Instant)>,
    restoring: bool,
    painted: bool,
    // Ignore automatic focus/read receipts on restore. Input is always live.
    awaiting_activity: bool,
    display: Display,
    focused: bool,
}

struct PendingLaunch {
    host: Host,
    core_id: String,
    outcome: oneshot::Receiver<Result<Terminal, String>>,
    generation: u64,
}

#[derive(Clone, Copy)]
struct WindowState {
    setup: ConnectionSetup,
    alerts: alerts::Pending,
    collapsed_hosts: Signal<HashSet<Host>>,
    menu_open: Signal<bool>,
    narrow_sidebar_open: Signal<bool>,
    viewer: Stored<Option<Viewer>>,
    pending_launch: Stored<Option<PendingLaunch>>,
    launching: Signal<bool>,
    terminal: ComponentRef<GhosttyTerminal>,
    find: terminal_tools::Find,
    terminal_grid: Stored<Option<(u64, Grid)>>,
    selected: Signal<Option<TerminalTarget>>,
    initial_target: Stored<Option<TerminalTarget>>,
    screen_grid: Signal<Option<Grid>>,
    viewport: Memo<Option<Grid>>,
    extent: Signal<Option<Size<Points>>>,
    display: Memo<Display>,
    foreground: Memo<bool>,
    terminal_focused: Signal<bool>,
    terminal_pressed: Stored<bool>,
    font: Signal<TerminalFont>,
    font_stack: Memo<SharedString>,
    option_as_alt: Signal<[bool; 2]>,
    cell: Memo<CellMetrics>,
    scrollbar_cols: f32,
    attached: Signal<bool>,
    seen_turn: Stored<Option<u64>>,
    recovery: Stored<recovery::Retry>,
    now_ms: Signal<u64>,
    notice: Signal<String>,
    generation: Signal<u64>,
    #[cfg(feature = "mobile")]
    mobile: mobile::Session,
}

impl WindowState {
    fn available(self, target: &TerminalTarget) -> bool {
        self.setup.machine(&target.host).is_some_and(|machine| {
            machine.listing.with_untracked(|list| {
                list.connected && list.live(&target.address, &target.identity).is_some()
            })
        })
    }

    fn note_activity(self) {
        self.viewer.with(|viewer| {
            if let Some(viewer) = viewer {
                viewer.awaiting_activity = false;
            }
        });
    }

    fn attach(self, target: TerminalTarget) {
        if self.selected.get_untracked().as_ref() == Some(&target) && self.attached.get_untracked()
        {
            self.narrow_sidebar_open.set(false);
            self.note_activity();
            self.focus_terminal();
            return;
        }
        if !self.available(&target) {
            self.notice.set("Select an available terminal".into());
            return;
        }
        self.start_attachment(target, false);
    }

    fn start_attachment(self, target: TerminalTarget, restoring: bool) {
        let Some(endpoint) = self
            .setup
            .machine(&target.host)
            .and_then(|machine| machine.endpoint)
        else {
            return;
        };
        let Some(grid) = self.viewport.get_untracked() else {
            self.notice.set("Terminal view is still opening".into());
            return;
        };
        if restoring {
            self.generation.update(|n| *n = n.wrapping_add(1));
        } else {
            self.narrow_sidebar_open.set(false);
            self.detach("Opening terminal…");
            self.setup.pick(target.host.clone());
            self.collapsed_hosts.update(|hosts| {
                hosts.remove(&target.host);
            });
        }
        self.selected.set(Some(target.clone()));
        // The widget debounces layout resizes. Hold the attach grid until
        // the first paint is decoded at the requested geometry.
        self.screen_grid.set(Some(grid));
        let display = self.display.get_untracked();
        let request = AttachRequest {
            terminal: target.address,
            identity: target.identity,
            grid,
            display,
            history: if terminal_tools::enabled() {
                2_000
            } else {
                200
            },
            resumed: restoring,
        };
        self.viewer.replace(Some(Viewer {
            display,
            focused: false,
            awaiting_activity: restoring,
            restoring,
            painted: false,
            upload: None,
            attachment: Attachment::start(&settings().runtime, endpoint, request),
            grid_wait: Some((grid, Instant::now() + GRID_TIMEOUT)),
        }));
    }

    fn set_label(self, target: &TerminalTarget, label: Label) {
        let Some(machine) = self.setup.machine(&target.host) else {
            return;
        };
        let result = machine.edit_label(target, label);
        let generation = self.generation.get_untracked();
        self.setup.await_result(async move {
            let outcome = match result {
                Ok(receive) => receive
                    .await
                    .unwrap_or_else(|_| Err("Connection closed".into())),
                Err(error) => Err(error),
            };
            if let Err(error) = outcome
                && generation == self.generation.get_untracked()
            {
                self.notice
                    .set(format!("Couldn’t update terminal label — {error}"));
            }
        });
    }

    fn forget_host(self, host: &Host) {
        let canceled_launch = self.pending_launch.with(|pending| {
            if pending.as_ref().is_some_and(|launch| &launch.host == host) {
                pending.take();
                true
            } else {
                false
            }
        });
        if canceled_launch {
            self.launching.set(false);
            self.notice.set(String::new());
        }
        if self.has_selection_on(host) {
            self.detach("");
        }
        self.collapsed_hosts.update(|hosts| {
            hosts.remove(host);
        });
    }

    fn has_selection_on(self, host: &Host) -> bool {
        self.selected
            .with_untracked(|selected| selected.as_ref().is_some_and(|target| &target.host == host))
    }

    fn detach(self, notice: &str) {
        self.recovery.replace(recovery::Retry::default());
        self.seen_turn.replace(None);
        self.find.reset();
        self.terminal_focused.set(false);
        self.terminal_pressed.replace(false);
        self.generation
            .update(|value| *value = value.wrapping_add(1));
        self.viewer.replace(None);
        self.selected.set(None);
        self.attached.set(false);
        self.screen_grid.set(None);
        self.notice.set(notice.to_owned());
    }

    fn command(self, command: ViewerCommand) {
        if !self.attached.get_untracked() {
            return;
        }
        let error = self.viewer.with(|viewer| {
            let viewer = viewer.as_mut()?;
            if matches!(command, ViewerCommand::Input(_)) {
                viewer.awaiting_activity = false;
            }
            viewer.attachment.send(command).err()
        });
        if let Some(error) = error {
            self.detach(&error);
        }
    }

    fn launch(self, host: Host, inherit: bool) {
        if self.launching.get_untracked() {
            return;
        }
        let Some(machine) = self
            .setup
            .machine(&host)
            .filter(|m| m.endpoint.is_some() && m.listing.with_untracked(|l| l.connected))
        else {
            self.notice
                .set("Connect to the machine to start a terminal".into());
            return;
        };
        let Some(endpoint) = machine.endpoint else {
            return;
        };
        let (core_id, cwd) = machine.listing.with_untracked(|l| {
            let cwd = self.selected.with_untracked(|selected| {
                let t = selected.as_ref().filter(|t| inherit && t.host == host)?;
                l.live(&t.address, &t.identity)?
                    .directory()
                    .map(str::to_owned)
            });
            (l.core_id.clone(), cwd)
        });
        let Some(grid) = self.viewport.get_untracked() else {
            self.notice.set("Terminal view is still opening".into());
            return;
        };
        self.pending_launch.replace(Some(PendingLaunch {
            host,
            core_id: core_id.clone(),
            outcome: start_shell(
                &settings().runtime,
                endpoint,
                grid,
                self.display.get_untracked(),
                core_id,
                cwd,
            ),
            generation: self.generation.get_untracked(),
        }));
        self.launching.set(true);
        self.notice.set("Starting terminal…".into());
    }

    fn update_launch(self) -> bool {
        let completed = self.pending_launch.with(|slot| {
            let pending = slot.as_mut()?;
            let result = match pending.outcome.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) => return None,
                Err(oneshot::error::TryRecvError::Closed) => Err(
                    "The launch connection closed. Check the terminal list before retrying.".into(),
                ),
            };
            let scope = (
                pending.host.clone(),
                pending.core_id.clone(),
                pending.generation,
            );
            *slot = None;
            Some((scope, result))
        });
        let Some(((host, core_id, generation), result)) = completed else {
            return false;
        };
        self.launching.set(false);
        match result {
            Ok(terminal)
                if terminal.available()
                    && generation == self.generation.get_untracked()
                    && self.setup.machine(&host).is_some_and(|machine| {
                        machine
                            .listing
                            .with_untracked(|list| list.connected && list.core_id == core_id)
                    }) =>
            {
                // A successful run identifies this launch's terminal even if
                // the event subscription has not published its record yet.
                self.start_attachment(
                    TerminalTarget {
                        identity: terminal.identity(&core_id),
                        host,
                        address: terminal.address,
                    },
                    false,
                );
                return true;
            }
            Ok(terminal) => self.notice.set(format!("Started {}", terminal.label())),
            Err(error) => self.notice.set(error),
        }
        false
    }

    fn update(self) {
        #[cfg(feature = "mobile")]
        if self.mobile.is_suspended() {
            return;
        }
        self.setup.update(self);
        if self.restore_initial() || self.restore() {
            return;
        }
        if self.update_launch() {
            return;
        }
        let Some((generation, actual_grid)) = self.terminal_grid.get() else {
            return;
        };
        if generation != self.generation.get_untracked() {
            return;
        }
        let Some(api) = self.terminal_handle() else {
            return;
        };
        let mut retry = false;
        let updates = self.viewer.with(|viewer| {
            let Some(viewer) = viewer else { return Ok(()) };
            if let Some((grid, deadline)) = viewer.grid_wait {
                if actual_grid != grid {
                    return if Instant::now() >= deadline {
                        Err(format!(
                            "Expected {}×{} terminal grid, got {}×{}",
                            grid.cols, grid.rows, actual_grid.cols, actual_grid.rows
                        ))
                    } else {
                        Ok(())
                    };
                }
                viewer.grid_wait = None;
            }
            // Automatic recovery keeps the same viewing interval. A second
            // client can mark this turn unread until we actually look again.
            if viewer.painted && !viewer.awaiting_activity {
                self.mark_visible();
            }
            let mut consumed = 0;
            for _ in 0..8 {
                match viewer.attachment.events.try_recv() {
                    Ok(ViewerEvent::Attached(grid)) => {
                        if !viewer.restoring
                            && let Some(target) = self.selected.get_untracked()
                        {
                            self.setup.save_terminal(&target);
                        }
                        self.attached.set(true);
                        self.notice.set(String::new());
                        if (!viewer.restoring || !settings().frontend.is_mobile())
                            && !self.setup.editing_ssh.get_untracked()
                            && !self.narrow_sidebar_open.get_untracked()
                        {
                            api.focus();
                        }
                        if grid != actual_grid {
                            self.screen_grid.set(Some(grid));
                            viewer.grid_wait = Some((grid, Instant::now() + GRID_TIMEOUT));
                            break;
                        }
                    }
                    Ok(ViewerEvent::Output(bytes)) => {
                        api.write_bytes(&bytes);
                        if !viewer.painted {
                            viewer.painted = true;
                            self.recovery.replace(recovery::Retry::default());
                        }
                        consumed += bytes.len() as u32;
                    }
                    Ok(ViewerEvent::Ended(reason)) => return Err(reason),
                    Ok(ViewerEvent::Closed(reason)) => {
                        retry = self.attached.get_untracked() || viewer.restoring;
                        return Err(reason);
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        retry = self.attached.get_untracked() || viewer.restoring;
                        return Err("Terminal connection closed".into());
                    }
                }
            }
            if self.attached.get_untracked() {
                let display = self.display.get_untracked();
                if display != viewer.display {
                    viewer.attachment.send(ViewerCommand::Facts(display))?;
                    viewer.display = display;
                }
                let focused = self.view_focused();
                if focused != viewer.focused {
                    if !viewer.awaiting_activity {
                        viewer.attachment.send(ViewerCommand::Focus(focused))?;
                    }
                    // Automatic focus on relaunch must not mark a turn seen.
                    if !focused || self.seen_turn.get().is_some() {
                        viewer.awaiting_activity = false;
                    }
                    viewer.focused = focused;
                }
            }
            if consumed > 0 {
                self.screen_grid.set(None);
                viewer.attachment.send(ViewerCommand::Consumed(consumed))?;
            }
            Ok(())
        });
        if let Err(error) = updates {
            if retry {
                self.recover(&error);
            } else {
                self.detach(&error);
            }
        }
    }

    fn mark_visible(self) {
        if !self.view_focused() {
            self.seen_turn.replace(None);
            return;
        }
        self.selected.with_untracked(|target| {
            let Some(target) = target else { return };
            let Some(machine) = self.setup.machine(&target.host) else {
                return;
            };
            let mark = machine.listing.with_untracked(|list| {
                let t = list.live(&target.address, &target.identity)?;
                if !list.connected || self.seen_turn.get() == Some(t.turn) {
                    return None;
                }
                self.seen_turn.replace(Some(t.turn));
                t.seen().is_none_or(|seen| seen < t.turn).then_some(t.turn)
            });
            if let Some(turn) = mark {
                self.set_label(target, Label::Seen(turn));
            }
        });
    }

    fn view_focused(self) -> bool {
        #[cfg(all(feature = "tui", not(target_os = "ios")))]
        if settings().frontend.is_tui() && !crate::tui::focused() {
            return false;
        }
        self.foreground.get_untracked()
            && !self.setup.editing_ssh.get_untracked()
            && !self.narrow_sidebar_open.get_untracked()
            && (self.terminal_focused.get_untracked()
                || self.terminal_pressed.get()
                || self.find.focused.get_untracked()
                || self.find.focus_pending.get_untracked()
                || settings().frontend.is_tui()
                || settings().frontend.is_mobile())
    }

    fn focus_terminal(self) {
        if !self.setup.editing_ssh.get_untracked()
            && self.attached.get_untracked()
            && (!settings().frontend.is_mobile() || !self.narrow_sidebar_open.get_untracked())
            && let Some(api) = self.terminal_handle()
        {
            api.focus();
        }
    }

    fn terminal_handle(self) -> Option<Rc<GhosttyTerminalApi>> {
        self.terminal.api::<GhosttyTerminalApi>()
    }

    fn measured_viewport(self) -> Grid {
        self.viewport
            .get()
            .expect("viewport measured before attaching")
    }
}

fn native_display(dark: bool, cell: CellMetrics, scale: f32) -> Display {
    colors::display(dark, Some(cell.pixels(scale)))
}

#[component]
fn ClientWindow() -> impl IntoElement {
    let mobile = settings().frontend.is_mobile();
    let setup = ConnectionSetup::new(settings().endpoint.clone());
    let tui = settings().frontend.is_tui();
    let (saved, initial_target) = setup.desktop();
    // All native clients use the font. Keep the existing window and keyboard
    // preferences specific to the Mac.
    let prefs = if terminal_tools::enabled() {
        &saved
    } else {
        &DesktopPreferences::default()
    };
    let font = signal(TerminalFont::from_preferences(&saved));
    let font_stack = computed(move || {
        if tui {
            SharedString::default()
        } else {
            font.with(TerminalFont::stack)
        }
    });
    let cell = computed(move || {
        if tui {
            return CellMetrics::measure(true, nsh_ghostty::FONT_SIZE);
        }
        let size = font.with(|f| f32::from(f.size)) * font_scale();
        CellMetrics::measure_with_family(false, size, &font_stack.get())
    });
    let scrollbar_cols = if tui {
        f32::from(TUI_SCROLLBAR_COLS)
    } else {
        0.
    };
    let extent = signal(None::<Size<Points>>);
    let viewport = computed(move || {
        extent.get().map(|size| {
            let cell = cell.get();
            Grid {
                cols: (size.width.0 / cell.width - scrollbar_cols)
                    .floor()
                    .clamp(1., u16::MAX as f32) as u16,
                rows: (size.height.0 / cell.height)
                    .floor()
                    .clamp(1., u16::MAX as f32) as u16,
            }
        })
    });
    let state = WindowState {
        setup,
        alerts: alerts::pending(setup),
        collapsed_hosts: signal(HashSet::new()),
        menu_open: signal(false),
        narrow_sidebar_open: signal(false),
        viewer: stored(None),
        pending_launch: stored(None),
        launching: signal(false),
        terminal: component_ref::<GhosttyTerminal>(),
        find: terminal_tools::Find::new(),
        terminal_grid: stored(None),
        selected: signal(None),
        initial_target: stored(initial_target),
        screen_grid: signal(None),
        viewport,
        extent,
        terminal_focused: signal(false),
        terminal_pressed: stored(false),
        foreground: computed(|| {
            lifecycle() == Lifecycle::Active
                && window_state().is_none_or(|s| s.visible && s.focused && !s.minimized)
        }),
        display: computed(move || {
            #[cfg(all(feature = "tui", not(target_os = "ios")))]
            if settings().frontend.is_tui() {
                // Re-sample the outer terminal's pixel grid after a resize.
                extent.get();
                return crate::tui::display(dark());
            }
            let scale = window_state().map_or_else(pixel_ratio, |s| s.scale_factor);
            native_display(dark(), cell.get(), scale)
        }),
        cell,
        font,
        font_stack,
        option_as_alt: signal(prefs.option_as_alt),
        scrollbar_cols,
        attached: signal(false),
        seen_turn: stored(None),
        recovery: stored(recovery::Retry::default()),
        now_ms: signal(activity::now_ms()),
        notice: signal(String::new()),
        generation: signal(0),
        #[cfg(feature = "mobile")]
        mobile: mobile::Session::new(),
    };
    let banner = alerts::install(state);
    #[cfg(feature = "mobile")]
    if mobile {
        state.mobile.observe_lifecycle(state);
    }
    let prefers_sidebar_open = signal(!prefs.sidebar_hidden);
    let preferred_sidebar_width =
        signal(prefs.sidebar_width.map_or(DEFAULT_SIDEBAR_WIDTH, |width| {
            f32::from(width).max(MIN_SIDEBAR_WIDTH)
        }));
    if !tui {
        // Ignore the first layout and coalesce a drag or a run of zoom keys.
        let pending = stored(None::<Spawned<()>>);
        let previous = stored(None);
        effect(move || {
            let mut next = saved.clone();
            if terminal_tools::enabled() {
                next.sidebar_width = Some(preferred_sidebar_width.get().round() as u16);
                next.sidebar_hidden = !prefers_sidebar_open.get();
                next.option_as_alt = state.option_as_alt.get();
            }
            let current = font.get();
            next.font_family = current.family;
            next.font_size = Some(current.size);
            next.default_font_size = Some(DesktopPreferences::DEFAULT_FONT_SIZE);
            if previous
                .replace(Some(next.clone()))
                .is_some_and(|prev| prev != next)
            {
                if let Some(task) = pending.replace(None) {
                    task.cancel();
                }
                pending.replace(Some(set_timeout(Duration::from_millis(180), move || {
                    setup.save_desktop(next);
                })));
            }
        });
    }
    let window_width = signal(DEFAULT_WINDOW_WIDTH);
    let sidebar_fits = computed(move || {
        if mobile {
            idiom() != Idiom::Phone && window_width.get() >= MOBILE_SIDEBAR_WIDTH
        } else {
            window_width.get() >= MIN_SIDEBAR_WIDTH + MIN_TERMINAL_WIDTH
        }
    });
    let narrow_sidebar_open = state.narrow_sidebar_open;
    let sidebar_open = computed(move || {
        if sidebar_fits.get() {
            prefers_sidebar_open.get()
        } else {
            (narrow_sidebar_open.get() || mobile && state.selected.get().is_none())
                && !setup.editing_ssh.get()
        }
    });
    effect(move || {
        if sidebar_fits.get() {
            narrow_sidebar_open.set(false);
        }
    });
    let max_sidebar_width = computed(move || {
        let width = window_width.get();
        if sidebar_fits.get() {
            width - MIN_TERMINAL_WIDTH
        } else {
            width.max(MIN_SIDEBAR_WIDTH)
        }
    });
    let sidebar_width = computed(move || {
        if mobile && !sidebar_fits.get() {
            window_width.get()
        } else {
            preferred_sidebar_width
                .get()
                .min(max_sidebar_width.get())
                .min(window_width.get())
        }
    });
    let input_blocked = computed(move || {
        state.menu_open.get() || setup.editing_ssh.get() || narrow_sidebar_open.get()
    });
    // One pass can consume several Core frames. Publish the UI changes
    // together while Ghostty still sees each byte in stream order.
    set_interval(UPDATE_PERIOD, move || batch(|| state.update()));
    set_interval(Duration::from_secs(15), move || {
        state.now_ms.set(activity::now_ms())
    });

    let press_sidebar_button = move || {
        if setup.editing_ssh.get_untracked() {
            return;
        }
        if sidebar_fits.get_untracked() {
            prefers_sidebar_open.update(|open| *open = !*open);
            state.focus_terminal();
        } else {
            narrow_sidebar_open.update(|open| *open = !*open);
            if mobile && narrow_sidebar_open.get_untracked() {
                dismiss_keyboard();
            } else if !narrow_sidebar_open.get_untracked() {
                state.focus_terminal();
            }
        }
    };
    let shortcuts = KeyOptions {
        when: When::Always,
        over_focused: OverFocused::Always,
        ..Default::default()
    };
    let (new_key, clipboard_keys) = if settings().frontend.is_tui() {
        ("shift+F2", None)
    } else if cfg!(target_os = "macos") || mobile {
        ("mod+n", Some(("mod+c", "mod+v")))
    } else {
        ("ctrl+shift+n", Some(("ctrl+shift+c", "ctrl+shift+v")))
    };
    on_key_with(new_key, shortcuts, move |_| {
        if !input_blocked.get_untracked() {
            let host = state
                .selected
                .get_untracked()
                .map_or_else(|| setup.active.get_untracked(), |target| target.host);
            state.launch(host, true);
        }
    });
    if terminal_tools::enabled() {
        terminal_tools::bind_keys(state, input_blocked, shortcuts, press_sidebar_button);
    }
    effect(move || {
        if input_blocked.get() || state.find.focused.get() || state.find.focus_pending.get() {
            return;
        }
        if let Some((copy_key, paste_key)) = clipboard_keys {
            on_key_with(copy_key, shortcuts, move |_| terminal_tools::copy(state));
            on_key_with(paste_key, shortcuts, move |_| paste::clipboard(state));
        }
        if cfg!(target_vendor = "apple") && state.attached.get() {
            // Ghostty can pass ⌘V through when it has no text to paste.
            if settings().frontend.is_tui() {
                on_key_with("cmd+v", shortcuts, move |_| paste::clipboard(state));
            }
            on_key_with("ctrl+v", shortcuts, move |_| paste::ctrl_v(state));
        }
    });

    let body = view()
        .relative()
        .flex_1()
        .flex_row()
        .bg(colors::BACKGROUND)
        .on_layout(move |bounds: &Bounds<Points>| window_width.set(bounds.size.width.0))
        .child(when(sidebar_open, move || {
            terminal_sidebar(
                state,
                sidebar_width,
                max_sidebar_width,
                preferred_sidebar_width,
            )
            .style_when(
                move || !sidebar_fits.get(),
                |style| style.absolute().top_0().bottom_0().left_0().z_index(1),
            )
        }))
        .child(terminal_panel(state, input_blocked, sidebar_open))
        .child(when(
            move || setup.editing_ssh.get(),
            move || connection::panel(state),
        ))
        .child(
            window_header(
                state,
                sidebar_open,
                sidebar_width,
                sidebar_fits,
                press_sidebar_button,
            )
            .when(mobile, |header| header.child(alerts::banner(state, banner)))
            .z_index(2),
        );
    #[cfg(feature = "tui")]
    let body = body.when(settings().frontend.is_tui(), |body| {
        body.child(dynamic(move || {
            colors::tui::layer(if setup.editing_ssh.get() {
                "panel"
            } else {
                "page"
            })
        }))
    });
    if mobile {
        view()
            .flex_1()
            .bg(colors::BACKGROUND)
            .pt(|| safe_area().top)
            .pr(|| safe_area().right)
            .pb(|| safe_area().bottom.max(keyboard_height()))
            .pl(|| safe_area().left)
            .child(body)
            .into_element()
    } else {
        body.into_element()
    }
}

const MOBILE_SIDEBAR_WIDTH: f32 = 620.0;

fn title_bar_height() -> Points {
    if settings().frontend.is_mobile() {
        px(44.0)
    } else {
        title_bar().top.max(px(TITLE_BAR_HEIGHT))
    }
}

fn window_header(
    state: WindowState,
    sidebar_open: Memo<bool>,
    sidebar_width: Memo<f32>,
    sidebar_fits: Memo<bool>,
    on_press: impl Fn() + Copy + 'static,
) -> View {
    let mobile = settings().frontend.is_mobile();
    let tui = settings().frontend.is_tui();
    let narrow_mobile = move || mobile && !sidebar_fits.get();
    let stroke = colors::ACCENT;
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .h(title_bar_height)
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .pl(move || {
            if narrow_mobile() {
                return px(8.0);
            }
            let leading = title_bar().left + px(8.0);
            if sidebar_open.get() {
                px(sidebar_width.get()
                    - SIDEBAR_BORDER_WIDTH
                    - SIDEBAR_RIGHT_INSET
                    - sidebar::button_width())
                .max(leading)
            } else {
                leading
            }
        })
        .window_drag(!mobile)
        .child(when(
            move || {
                !state.setup.editing_ssh.get()
                    && (!narrow_mobile() || state.selected.with(Option::is_some))
            },
            move || {
                sidebar::icon_button(
                    dynamic(move || {
                        if narrow_mobile() {
                            text(if sidebar_open.get() { "›" } else { "‹" })
                                .typography(Font::Back)
                                .text_color(stroke)
                                .into_element()
                        } else if tui {
                            sidebar::tui_button_face(if sidebar_open.get() { "◀" } else { "▶" })
                                .into_element()
                        } else {
                            view()
                                .w(px(15.0))
                                .h(px(12.0))
                                .rounded(px(3.0))
                                .border(px(1.0))
                                .border_color(colors::SECONDARY)
                                .child(view().ml(px(4.0)).w(px(1.0)).h_full().bg(colors::SECONDARY))
                                .into_element()
                        }
                    }),
                    move || {
                        if narrow_mobile() && sidebar_open.get() {
                            "Return to Terminal"
                        } else if narrow_mobile() {
                            "Show Hosts"
                        } else if sidebar_open.get() {
                            "Hide Sidebar"
                        } else {
                            "Show Sidebar"
                        }
                    },
                    on_press,
                )
                .window_drag(false)
            },
        ))
        .child(sidebar::count_badge(move || {
            if sidebar_open.get() || state.setup.editing_ssh.get() {
                0
            } else {
                state.alerts.with(BTreeMap::len)
            }
        }))
}

fn terminal_panel(
    state: WindowState,
    input_blocked: Memo<bool>,
    sidebar_open: Memo<bool>,
) -> impl IntoElement {
    let tui = settings().frontend.is_tui();
    let find_open = move || terminal_tools::enabled() && state.find.open.get();
    view()
        .flex_1()
        .min_w(px(0.0))
        .flex_col()
        .pt(move || title_bar_height() + px(10.0))
        .pl(px(10.0))
        // Give the TUI scrollbar the existing right margin.
        .pr(px(if tui { 0.0 } else { 10.0 }))
        .child(
            view()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .when(tui, |panel| {
                    #[cfg(feature = "tui")]
                    let panel = panel.child(when(
                        move || state.selected.with(Option::is_some),
                        || colors::tui::layer("terminal"),
                    ));
                    terminal_tools::tui_keys(panel, state.terminal)
                })
                .when(terminal_tools::enabled(), |panel| {
                    #[cfg(target_os = "macos")]
                    let panel = panel
                        // NSH reports the press before transferring focus from
                        // Find to the terminal. Keep the initial mouse-down.
                        .on_touch(move |event: &nsh_core::TouchEvent| {
                            use nsh_core::TouchPhase;
                            if event.phase == TouchPhase::Start {
                                state.note_activity();
                            }
                            if event.phase != TouchPhase::Move {
                                state
                                    .terminal_pressed
                                    .replace(event.phase == TouchPhase::Start);
                            }
                        })
                        .on_file_drop(move |event: &nsh_core::element::FileDropEvent| {
                            if !input_blocked.get_untracked() && !state.find.focused.get_untracked()
                            {
                                paste::drop_files(state, event);
                            }
                        });
                    panel
                })
                .on_layout(move |bounds: &Bounds<Points>| {
                    if state.extent.get_untracked() != Some(bounds.size) {
                        state.extent.set(Some(bounds.size));
                    }
                })
                .child(when(
                    move || state.selected.with(Option::is_some),
                    move || {
                        let terminal = dynamic(move || terminal_view(state, input_blocked));
                        // AppKit can scroll the focused input into view while the
                        // old grid is still wider than the newly opened sidebar
                        // allows. Clip the temporary grid without a second scroll
                        // offset. Ghostty owns scrolling inside the Mac terminal.
                        if cfg!(target_os = "macos") && !tui {
                            return terminal;
                        }
                        // Only the terminal's own scrollbar should reserve cells.
                        // A larger replay grid can overflow on either axis.
                        scroll()
                            .horizontal()
                            .scrollbar(false)
                            .h_full()
                            .min_w(px(0.0))
                            .child(
                                scroll()
                                    .scrollbar(false)
                                    // Let the terminal receive taps that dismiss its selection.
                                    .when(cfg!(target_os = "ios"), |s| {
                                        s.keyboard_taps(KeyboardTaps::Handled)
                                    })
                                    .w(move || pane_size(state, true))
                                    .h(move || {
                                        px(state.cell.get().height
                                            * (f32::from(state.measured_viewport().rows) + 0.1))
                                    })
                                    .child(terminal),
                            )
                            .into_element()
                    },
                ))
                .child(when(
                    move || state.selected.get().is_none() && !state.launching.get(),
                    move || {
                        view()
                            .absolute()
                            .inset_0()
                            .items_center()
                            .justify_center()
                            .px(px(12.0))
                            .pointer_events(PointerEvents::None)
                            .child(
                                text(move || {
                                    if !sidebar_open.get() {
                                        return "Choose a terminal";
                                    }
                                    if state.setup.machines.with(|machines| {
                                        machines.iter().any(|machine| {
                                            machine.listing.with(|list| {
                                                list.connected
                                                    && list
                                                        .terminals
                                                        .values()
                                                        .any(Terminal::available)
                                            })
                                        })
                                    }) {
                                        "Choose a terminal"
                                    } else {
                                        "Open a terminal from the sidebar"
                                    }
                                })
                                .typography(Font::Body)
                                .text_color(colors::SECONDARY),
                            )
                    },
                )),
        )
        .child(
            view()
                .bg(colors::PANEL)
                .min_h(px(23.0))
                .when(terminal_tools::enabled(), |footer| footer.h(px(27.0)))
                .flex_row()
                .items_center()
                .when(terminal_tools::enabled(), |footer| {
                    footer.child(terminal_tools::find_bar(state))
                })
                .child(when(
                    move || !find_open(),
                    move || {
                        text(move || {
                            let notice = state.notice.get();
                            if notice.is_empty()
                                && !sidebar_open.get()
                                && let Some(target) = state.selected.get()
                                && let Some(machine) = state.setup.machine(&target.host)
                            {
                                return machine.label();
                            }
                            notice
                        })
                        .flex_1()
                        .when(tui, |notice| notice.min_w(px(0.0)))
                        .typography(Font::Secondary)
                        .text_color(colors::SECONDARY)
                    },
                ))
                .when(tui, |footer| {
                    footer.child(
                        text("F10 Exit")
                            .flex_shrink_0()
                            .ml(px(8.0))
                            .typography(Font::Label)
                            .text_color(colors::MUTED),
                    )
                }),
        )
        .child(when(
            // Keep the key row in the measured viewport during reconnect.
            // Reinserting it after attach would send a spurious resize to Core.
            move || {
                settings().frontend.is_mobile()
                    && state.selected.with(Option::is_some)
                    && !input_blocked.get()
            },
            move || {
                #[cfg(feature = "mobile")]
                return mobile::keyboard_keys(state);
                #[cfg(not(feature = "mobile"))]
                view()
            },
        ))
}

fn terminal_choices(list: &Listing) -> impl Iterator<Item = (&Terminal, String)> {
    let live = || list.terminals.values().filter(|t| t.available());
    live()
        .filter(|t| t.pinned())
        .chain(live().filter(|t| !t.pinned()))
        .scan(BTreeMap::new(), |counts, terminal| {
            let name = terminal.label();
            let count = counts.entry(name.clone()).or_insert(0);
            *count += 1;
            let label = if *count == 1 {
                name
            } else {
                format!("{name} {count}")
            };
            Some((terminal, label))
        })
}

fn terminal_view(state: WindowState, input_blocked: Memo<bool>) -> AnyElement {
    // A pending native input composition belongs to its original attachment.
    let generation = state.generation.get();
    let width = move || pane_size(state, true);
    let height = move || pane_size(state, false);
    let option_side = signal(0u8);
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    if terminal_tools::enabled() {
        nsh_core::element::on_host_event(crate::desktop::OPTION_EVENT, move |value| {
            option_side.set(value.as_u64().unwrap_or_default() as u8);
        });
    }
    let on_data = move |bytes: &[u8], automatic: bool| {
        if state.generation.get_untracked() != generation {
            return;
        }
        if !automatic
            && (input_blocked.get_untracked()
                || (state.find.focused.get_untracked() && !state.terminal_pressed.get())
                || state.find.focus_pending.get_untracked())
        {
            return;
        }
        if bytes.len() > MAX_INPUT_BYTES {
            if state.attached.get_untracked() {
                state.notice.set("Terminal input exceeds 256 KiB".into());
            }
            return;
        }
        #[cfg(all(target_os = "macos", feature = "tui"))]
        if !automatic && settings().frontend.is_tui() && paste::finder_file(state, bytes) {
            return;
        }
        let command = if automatic {
            ViewerCommand::Automatic(bytes.to_vec())
        } else {
            ViewerCommand::Input(bytes.to_vec())
        };
        state.command(command);
    };
    let on_grid = move |cols: u32, rows: u32| {
        if state.generation.get_untracked() == generation {
            let grid = Grid {
                cols: cols as u16,
                rows: rows as u16,
            };
            state.terminal_grid.replace(Some((generation, grid)));
            // The first paint may need a temporary grid different from our pane.
            if state.screen_grid.get_untracked().is_none() {
                state.command(ViewerCommand::Resize(grid));
            }
        }
    };
    ghostty_terminal()
        .key(generation.to_string())
        .component_ref(&state.terminal)
        .tui(settings().frontend.is_tui())
        .font_family(move || state.font_stack.get())
        .font_size(move || state.cell.get().font_size)
        .option_as_alt(move || {
            let [left, right] = state.option_as_alt.get();
            match option_side.get() {
                2 => right,
                3 => left || right,
                // Unsided Option events use the primary (left) setting.
                _ => left,
            }
        })
        .external_reports(true)
        // A remote program may retain RGB text from a different appearance.
        .minimum_contrast(4.5)
        .on_open_link(move |uri: &SharedString| {
            if terminal_tools::enabled()
                && state.generation.get_untracked() == generation
                && state.attached.get_untracked()
                && !input_blocked.get_untracked()
            {
                let result = open_url(uri.to_string());
                state.setup.await_result(async move {
                    if !result.await && state.generation.get_untracked() == generation {
                        state.notice.set("Couldn’t open this web link".into());
                    }
                });
            }
        })
        .on_focus_changed(move |focused: &bool| {
            if state.generation.get_untracked() == generation {
                state.terminal_focused.set(*focused);
                if *focused && !state.find.open.get_untracked() {
                    state.find.focus_pending.set(false);
                }
            }
        })
        .clipboard_write(
            cfg!(target_os = "macos")
                && (settings().frontend.is_tui()
                    || state.selected.with_untracked(|target| {
                        target
                            .as_ref()
                            .is_some_and(|t| matches!(t.host, Host::Ssh(_)))
                    })),
        )
        .on_failure(move |error: &SharedString| {
            if state.generation.get_untracked() == generation {
                state.detach(&format!("Terminal error — {error}"));
            }
        })
        .on_clipboard_write(move |text: &SharedString| {
            if state.generation.get_untracked() == generation && state.attached.get_untracked() {
                drop(set_clipboard_text(text.to_string()));
            }
        })
        .w(width)
        .h(height)
        .flex_shrink(0.0)
        .on_input(move |bytes: &Vec<u8>| on_data(bytes, false))
        .on_reply(move |bytes: &Vec<u8>| on_data(bytes, true))
        .when(terminal_tools::enabled(), |terminal| {
            terminal.on_context_menu(move |selected: &bool| {
                if !input_blocked.get_untracked() && state.generation.get_untracked() == generation
                {
                    terminal_tools::open_menu(state, generation, *selected);
                }
            })
        })
        .on_resize(move |event: &GhosttyTerminalEvent| {
            if let GhosttyTerminalEvent::Resize(cols, rows) = *event {
                on_grid(cols, rows);
            }
        })
        .into_element()
}

fn pane_size(state: WindowState, horizontal: bool) -> Points {
    let (grid, extra) = match state.screen_grid.get() {
        Some(grid) => (grid, 0.5),
        None => (state.measured_viewport(), 0.1),
    };
    if horizontal {
        px(state.cell.get().width * (f32::from(grid.cols) + state.scrollbar_cols + extra))
    } else {
        px(state.cell.get().height * (f32::from(grid.rows) + extra))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switcher_numbers_matching_directory_and_agent_labels_in_sidebar_order() {
        let mut listing = Listing::default();
        for (id, program, pinned, state) in [
            ("t1", "pi", false, "live"),
            ("t2", "pi", true, "live"),
            ("t3", "pi", true, "finished"),
            ("t4", "codex", false, "live"),
            ("t5", "zsh", false, "live"),
        ] {
            let terminal: Terminal = serde_json::from_value(serde_json::json!({
                "address": id, "argv": [program], "cwd": "/work/herdrlet", "state": state,
                "pid": 123, "labels": {"herdr.pinned": if pinned {"1"} else {""}}
            }))
            .unwrap();
            listing.terminals.insert(id.into(), terminal);
        }
        let rows: Vec<_> = terminal_choices(&listing)
            .map(|(t, label)| (t.address.as_str(), label))
            .collect();
        assert_eq!(
            rows,
            [
                ("t2", "π herdrlet".to_owned()),
                ("t1", "π herdrlet 2".to_owned()),
                ("t4", ">_ herdrlet".to_owned()),
                ("t5", "herdrlet".to_owned()),
            ]
        );
    }

    #[test]
    fn display_follows_theme_and_reports_physical_pixels() {
        assert_eq!(
            native_display(
                false,
                CellMetrics {
                    width: 7.83,
                    height: 18.,
                    font_size: 13.
                },
                2.
            ),
            Display {
                fg: 0x5c6166,
                bg: 0xfcfcfc,
                cursor: 0xa04700,
                cell: Some([16, 36])
            }
        );
        assert_eq!(
            native_display(
                true,
                CellMetrics {
                    width: 7.83,
                    height: 18.,
                    font_size: 13.
                },
                3.
            ),
            Display {
                fg: 0xbfbdb6,
                bg: 0x10141c,
                cursor: 0xe6b450,
                cell: Some([23, 54])
            }
        );
    }
}
