mod activity;
mod connection;
#[cfg(feature = "mobile")]
mod mobile;
mod palette;
mod sidebar;
mod terminal_tools;
#[cfg(feature = "tui")]
mod tui_terminal;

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
        desktop::{OpenChange, quit, title_bar, window as app_window},
    },
    keymap::When,
    platform::Idiom,
    prelude::*,
};
use nsh_ghostty::{
    GhosttyTerminal, GhosttyTerminalApi, GhosttyTerminalEvent, TerminalRendererMode,
    TerminalThemeName, ghostty_terminal, painter::format_font_css,
};
use tokio::{runtime::Handle, sync::oneshot};

use self::{connection::ConnectionSetup, palette as colors, sidebar::terminal_sidebar};

use crate::{
    Frontend,
    core::{Attachment, Grid, Listing, Terminal, ViewerCommand, ViewerEvent, start_shell},
    hosts::Host,
    wire::Endpoint,
};

const DEFAULT_WINDOW_WIDTH: f32 = 920.0;
const DEFAULT_SIDEBAR_WIDTH: f32 = 228.0;
const MIN_SIDEBAR_WIDTH: f32 = 168.0;
const MIN_TERMINAL_WIDTH: f32 = 240.0;
const SIDEBAR_BORDER_WIDTH: f32 = 1.0;
const SIDEBAR_BUTTON_WIDTH: f32 = 28.0;
const SIDEBAR_RIGHT_INSET: f32 = 10.0;
const TITLE_BAR_HEIGHT: f32 = 36.0;
#[cfg(any(target_os = "macos", target_os = "ios"))]
const FONT: &str = "Menlo";
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
const FONT: &str = "monospace";
const FONT_SIZE: f32 = 13.0;
pub(crate) const LINE_HEIGHT: f32 = 18.0;
const UPDATE_PERIOD: Duration = Duration::from_millis(12);
const GRID_TIMEOUT: Duration = Duration::from_secs(2);
struct Settings {
    runtime: Handle,
    endpoint: Option<Endpoint>,
    frontend: Frontend,
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

pub fn configure(runtime: Handle, endpoint: Option<Endpoint>, frontend: Frontend) {
    let _ = SETTINGS.set(Settings {
        runtime,
        endpoint,
        frontend,
    });
}

fn settings() -> &'static Settings {
    SETTINGS
        .get()
        .expect("configured before creating the window")
}

#[derive(Clone, Debug, PartialEq, Event)]
enum FeedEvent {
    #[args(active)]
    Feeding(bool),
}

#[component]
pub fn App() -> impl IntoElement {
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    if !settings().frontend.is_tui() && crate::desktop::update_assets().is_some() {
        use nsh_core::runtime::{UpdatePromptOptions, prompt_for_update};
        spawn(prompt_for_update(
            UpdatePromptOptions::default().quiet(true),
        ));
    }
    let feeding = signal(false);
    let content = move || {
        client_window()
            .on_feeding(move |active: &bool| feeding.set(*active))
            .feeding(feeding)
    };
    if settings().frontend.is_mobile() {
        return content().into_element();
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
        .content(content)
        .into_element()
}

#[derive(Clone, Copy, PartialEq, Props)]
struct WindowProps {
    feeding: Prop<bool>,
}

struct Viewer {
    attachment: Attachment,
    grid_wait: Option<(Grid, Instant)>,
    focus_on_attach: bool,
    #[cfg(all(target_os = "macos", feature = "tui"))]
    clipboard: Option<Box<crate::tui::clipboard::ClipboardOutput>>,
}

struct PendingLaunch {
    host: Host,
    outcome: oneshot::Receiver<Result<Terminal, String>>,
    generation: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct TerminalTarget {
    host: Host,
    address: String,
}

enum TerminalHandle {
    Desktop(Rc<GhosttyTerminalApi>),
    #[cfg(feature = "tui")]
    Tui(Rc<nsh_base::TerminalApi>),
}

impl TerminalHandle {
    fn focus(&self) {
        match self {
            Self::Desktop(api) => api.focus(),
            #[cfg(feature = "tui")]
            Self::Tui(api) => api.focus(),
        }
    }

    fn write_bytes(&self, bytes: &[u8]) {
        match self {
            Self::Desktop(api) => api.write_bytes(bytes),
            #[cfg(feature = "tui")]
            Self::Tui(api) => api.write_bytes(bytes),
        }
    }
}

#[derive(Clone, Copy)]
struct WindowState {
    setup: ConnectionSetup,
    collapsed_hosts: Signal<HashSet<Host>>,
    menu_open: Signal<bool>,
    narrow_sidebar_open: Signal<bool>,
    viewer: Stored<Option<Viewer>>,
    pending_launch: Stored<Option<PendingLaunch>>,
    launching: Signal<bool>,
    terminal: ComponentRef<GhosttyTerminal>,
    find: terminal_tools::Find,
    #[cfg(feature = "tui")]
    tui_terminal: ComponentRef<nsh_base::Terminal>,
    #[cfg(feature = "tui")]
    tui_mouse: Stored<Option<nsh_ghostty::GhosttyCellMouse>>,
    #[cfg(feature = "tui")]
    tui_mouse_tracking: Signal<bool>,
    terminal_grid: Stored<Option<(u64, Grid)>>,
    selected: Signal<Option<TerminalTarget>>,
    screen_grid: Signal<Option<Grid>>,
    viewport: Signal<Option<Grid>>,
    cell_width: f32,
    attached: Signal<bool>,
    notice: Signal<String>,
    generation: Signal<u64>,
    #[cfg(feature = "mobile")]
    mobile: mobile::Session,
}

impl WindowState {
    fn attach(self, target: TerminalTarget) {
        if self.selected.get_untracked().as_ref() == Some(&target) {
            self.narrow_sidebar_open.set(false);
            self.focus_terminal();
            return;
        }
        if !self.setup.machine(&target.host).is_some_and(|machine| {
            machine.listing.with_untracked(|list| {
                list.connected
                    && list
                        .terminals
                        .get(&target.address)
                        .is_some_and(Terminal::available)
            })
        }) {
            self.notice.set("Select an available terminal".into());
            return;
        }
        self.start_attachment(target, true);
    }

    fn start_attachment(self, target: TerminalTarget, focus_on_attach: bool) {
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
        self.narrow_sidebar_open.set(false);
        #[cfg(feature = "mobile")]
        self.mobile.clear_restore();
        self.detach("Opening terminal…");
        self.setup.pick(target.host.clone());
        self.collapsed_hosts.update(|hosts| {
            hosts.remove(&target.host);
        });
        self.selected.set(Some(target.clone()));
        // The widget debounces layout resizes. Hold the attach grid until
        // the first paint is decoded at the requested geometry.
        self.screen_grid.set(Some(grid));
        self.viewer.replace(Some(Viewer {
            #[cfg(all(target_os = "macos", feature = "tui"))]
            clipboard: settings().frontend.is_tui().then(Box::default),
            attachment: Attachment::start(
                &settings().runtime,
                endpoint,
                target.address,
                grid,
                if terminal_tools::enabled() {
                    2_000
                } else {
                    200
                },
            ),
            grid_wait: Some((grid, Instant::now() + GRID_TIMEOUT)),
            focus_on_attach,
        }));
    }

    fn detach_host(self, host: &Host) {
        if self.has_selection_on(host) {
            #[cfg(feature = "mobile")]
            if settings().frontend.is_mobile() {
                self.mobile.restore_current(self);
                return;
            }
            self.detach("Terminal connection closed");
        }
    }

    fn forget_host(self, host: &Host) {
        #[cfg(feature = "mobile")]
        self.mobile.forget(host);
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
        self.find.reset();
        #[cfg(feature = "tui")]
        {
            self.tui_mouse.replace(None);
            self.tui_mouse_tracking.set(false);
        }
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
            viewer
                .as_ref()
                .is_some_and(|viewer| viewer.attachment.commands.try_send(command).is_err())
        });
        if error {
            self.detach("Terminal connection could not keep up. Open it again.");
        }
    }

    fn launch(self, host: Host) {
        if self.launching.get_untracked() {
            return;
        }
        let Some(endpoint) = self
            .setup
            .machine(&host)
            .filter(|machine| machine.listing.with_untracked(|listing| listing.connected))
            .and_then(|machine| machine.endpoint)
        else {
            self.notice
                .set("Connect to the machine to start a terminal".into());
            return;
        };
        let Some(grid) = self.viewport.get_untracked() else {
            self.notice.set("Terminal view is still opening".into());
            return;
        };
        self.pending_launch.replace(Some(PendingLaunch {
            host,
            outcome: start_shell(&settings().runtime, endpoint, grid),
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
            let scope = (pending.host.clone(), pending.generation);
            *slot = None;
            Some((scope, result))
        });
        let Some(((host, generation), result)) = completed else {
            return false;
        };
        self.launching.set(false);
        match result {
            Ok(terminal)
                if terminal.available()
                    && generation == self.generation.get_untracked()
                    && self.setup.machine(&host).is_some_and(|machine| {
                        machine.listing.with_untracked(|list| list.connected)
                    }) =>
            {
                // A successful run identifies this launch's terminal even if
                // the event subscription has not published its record yet.
                self.start_attachment(
                    TerminalTarget {
                        host,
                        address: terminal.address,
                    },
                    true,
                );
                return true;
            }
            Ok(terminal) => self.notice.set(format!("Started {}", terminal.label())),
            Err(error) => self.notice.set(error),
        }
        false
    }

    fn update(self, cx: Scope<FeedEvent>) {
        #[cfg(feature = "mobile")]
        if self.mobile.is_suspended() {
            return;
        }
        self.setup.update(self);
        #[cfg(feature = "mobile")]
        if self.mobile.restore(self) {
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
        let updates = self.viewer.with(|viewer| {
            let Some(viewer) = viewer else { return Ok(()) };
            if let Some((grid, deadline)) = viewer.grid_wait {
                if actual_grid != grid {
                    return if Instant::now() >= deadline {
                        Err(format!(
                            "Could not match the {}×{} terminal grid",
                            grid.cols, grid.rows
                        ))
                    } else {
                        Ok(())
                    };
                }
                viewer.grid_wait = None;
            }
            let mut consumed = 0;
            let mut first_output = true;
            for _ in 0..8 {
                match viewer.attachment.events.try_recv() {
                    Ok(ViewerEvent::Attached) => {
                        self.attached.set(true);
                        self.notice.set(String::new());
                        if viewer.focus_on_attach && !self.setup.editing_ssh.get_untracked() {
                            api.focus();
                        }
                    }
                    Ok(ViewerEvent::Output(bytes)) => {
                        #[cfg(all(target_os = "macos", feature = "tui"))]
                        if let Some(text) =
                            viewer.clipboard.as_mut().and_then(|clip| clip.feed(&bytes))
                        {
                            drop(set_clipboard(text));
                        }
                        if first_output {
                            // NSH delivers these markers and child Data events in emission order.
                            cx.emit(FeedEvent::Feeding(true));
                            first_output = false;
                        }
                        api.write_bytes(&bytes);
                        consumed += bytes.len() as u32;
                    }
                    Ok(ViewerEvent::Closed(reason)) => {
                        if !first_output {
                            cx.emit(FeedEvent::Feeding(false));
                        }
                        return Err(reason);
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        if !first_output {
                            cx.emit(FeedEvent::Feeding(false));
                        }
                        return Err("Terminal connection closed".into());
                    }
                }
            }
            if !first_output {
                cx.emit(FeedEvent::Feeding(false));
            }
            if consumed > 0 {
                #[cfg(feature = "tui")]
                if settings().frontend.is_tui() {
                    let tracking = self.tui_mouse.with(|mouse| {
                        mouse
                            .as_ref()
                            .is_some_and(nsh_ghostty::GhosttyCellMouse::is_tracking)
                    });
                    if self.tui_mouse_tracking.get_untracked() != tracking {
                        self.tui_mouse_tracking.set(tracking);
                    }
                }
                self.screen_grid.set(None);
                viewer
                    .attachment
                    .commands
                    .try_send(ViewerCommand::Consumed(consumed))
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        });
        if let Err(error) = updates {
            #[cfg(feature = "mobile")]
            if settings().frontend.is_mobile() && self.attached.get_untracked() {
                self.mobile.restore_current(self);
                return;
            }
            self.detach(&error);
        }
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

    fn terminal_handle(self) -> Option<TerminalHandle> {
        #[cfg(feature = "tui")]
        if settings().frontend.is_tui() {
            return self
                .tui_terminal
                .api::<nsh_base::TerminalApi>()
                .map(TerminalHandle::Tui);
        }
        self.terminal
            .api::<GhosttyTerminalApi>()
            .map(TerminalHandle::Desktop)
    }

    fn measured_viewport(self) -> Grid {
        self.viewport
            .get()
            .expect("viewport measured before attaching")
    }
}

#[component]
fn ClientWindow(props: WindowProps, cx: Scope<FeedEvent>) -> impl IntoElement {
    let mobile = settings().frontend.is_mobile();
    let setup = ConnectionSetup::new(settings().endpoint.clone());
    let cell_width = (measure_text(
        &format_font_css(FONT, FONT_SIZE, false, false),
        "0000000000",
    )
    .0 / 10.0)
        .max(1.0);
    let state = WindowState {
        setup,
        collapsed_hosts: signal(HashSet::new()),
        menu_open: signal(false),
        narrow_sidebar_open: signal(false),
        viewer: stored(None),
        pending_launch: stored(None),
        launching: signal(false),
        terminal: component_ref::<GhosttyTerminal>(),
        find: terminal_tools::Find::new(),
        #[cfg(feature = "tui")]
        tui_terminal: component_ref::<nsh_base::Terminal>(),
        #[cfg(feature = "tui")]
        tui_mouse: stored(None),
        #[cfg(feature = "tui")]
        tui_mouse_tracking: signal(false),
        terminal_grid: stored(None),
        selected: signal(None),
        screen_grid: signal(None),
        viewport: signal(None),
        cell_width,
        attached: signal(false),
        notice: signal(String::new()),
        generation: signal(0),
        #[cfg(feature = "mobile")]
        mobile: mobile::Session::new(),
    };
    #[cfg(feature = "mobile")]
    if mobile {
        state.mobile.observe_lifecycle(state);
    }
    let prefers_sidebar_open = signal(true);
    let preferred_sidebar_width = signal(DEFAULT_SIDEBAR_WIDTH);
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
    set_interval(UPDATE_PERIOD, move || state.update(cx));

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
        over_focused: true,
        ..Default::default()
    };
    let (new_key, clipboard_keys) = if settings().frontend.is_tui() {
        ("F2", None)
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
            state.launch(host);
        }
    });
    if terminal_tools::enabled() {
        terminal_tools::bind_keys(state, input_blocked, shortcuts);
    }
    effect(move || {
        let Some((copy_key, paste_key)) = clipboard_keys else {
            return;
        };
        if input_blocked.get() || state.find.focused.get() || state.find.focus_pending.get() {
            return;
        }
        on_key_with(copy_key, shortcuts, move |_| terminal_tools::copy(state));
        on_key_with(paste_key, shortcuts, move |_| terminal_tools::paste(state));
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
        .child(terminal_panel(
            state,
            props.feeding,
            input_blocked,
            sidebar_open,
        ))
        .child(when(
            move || setup.editing_ssh.get(),
            move || connection::panel(state),
        ))
        .child(when(
            move || !mobile || sidebar_fits.get() || state.selected.get().is_some(),
            move || {
                window_header(
                    sidebar_open,
                    sidebar_width,
                    sidebar_fits,
                    setup.editing_ssh,
                    press_sidebar_button,
                )
                .z_index(2)
            },
        ));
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
    sidebar_open: Memo<bool>,
    sidebar_width: Memo<f32>,
    sidebar_fits: Memo<bool>,
    editing_ssh: Signal<bool>,
    on_press: impl Fn() + Copy + 'static,
) -> View {
    let mobile = settings().frontend.is_mobile();
    let tui = settings().frontend.is_tui();
    let narrow_mobile = move || mobile && !sidebar_fits.get();
    let stroke = colors::MUTED;
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .h(title_bar_height)
        .flex_row()
        .items_center()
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
            move || !editing_ssh.get(),
            move || {
                sidebar::icon_button(
                    dynamic(move || {
                        if narrow_mobile() {
                            text(if sidebar_open.get() { "›" } else { "‹" })
                                .text_size(px(26.0))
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
}

fn terminal_panel(
    state: WindowState,
    feeding: Prop<bool>,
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
        .px(px(10.0))
        .child(
            view()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .on_layout(move |bounds: &Bounds<Points>| {
                    let next = Grid {
                        cols: (bounds.size.width.0 / state.cell_width)
                            .floor()
                            .clamp(1.0, u16::MAX as f32) as u16,
                        rows: (bounds.size.height.0 / LINE_HEIGHT)
                            .floor()
                            .clamp(1.0, u16::MAX as f32) as u16,
                    };
                    if state.viewport.get_untracked() != Some(next) {
                        state.viewport.set(Some(next));
                    }
                })
                .child(when(
                    move || state.selected.with(Option::is_some),
                    move || {
                        scroll().horizontal().h_full().min_w(px(0.0)).child(
                            scroll()
                                // Let the terminal receive taps that dismiss its selection.
                                .when(cfg!(target_os = "ios"), |s| {
                                    s.keyboard_taps(KeyboardTaps::Handled)
                                })
                                .w(move || pane_size(state, true))
                                .h(move || {
                                    px(LINE_HEIGHT
                                        * (f32::from(state.measured_viewport().rows) + 0.1))
                                })
                                .child(dynamic(move || {
                                    terminal_view(state, feeding, input_blocked)
                                })),
                        )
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
                                .text_size(px(14.0))
                                .text_color(colors::SECONDARY),
                            )
                    },
                )),
        )
        .child(
            view()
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
                        .text_size(px(12.0))
                        .text_color(colors::SECONDARY)
                    },
                ))
                .when(tui, |footer| {
                    footer.child(
                        text("F10 Exit")
                            .flex_shrink_0()
                            .ml(px(8.0))
                            .text_size(px(12.0))
                            .text_color(colors::MUTED),
                    )
                }),
        )
        .child(when(
            move || settings().frontend.is_mobile() && state.attached.get() && !input_blocked.get(),
            move || {
                #[cfg(feature = "mobile")]
                return mobile::keyboard_keys(state);
                #[cfg(not(feature = "mobile"))]
                view()
            },
        ))
}

fn terminal_choices(list: &Listing) -> impl Iterator<Item = (&Terminal, String)> {
    list.terminals
        .values()
        .filter(|terminal| terminal.available())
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

fn terminal_view(state: WindowState, feeding: Prop<bool>, input_blocked: Memo<bool>) -> AnyElement {
    // A pending native input composition belongs to its original attachment.
    let generation = state.generation.get();
    let width = move || pane_size(state, true);
    let height = move || pane_size(state, false);
    let on_data = move |bytes: &[u8]| {
        if state.generation.get_untracked() != generation {
            return;
        }
        let automatic = feeding.get_untracked();
        if !automatic && (input_blocked.get_untracked() || state.find.focus_pending.get_untracked())
        {
            return;
        }
        if bytes.len() > 256 * 1024 {
            if state.attached.get_untracked() {
                state.notice.set("Terminal input exceeds 256 KiB".into());
            }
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
            state.command(ViewerCommand::Resize(grid));
        }
    };
    #[cfg(feature = "tui")]
    if settings().frontend.is_tui() {
        return tui_terminal::terminal_view(
            state,
            generation,
            width,
            height,
            input_blocked,
            move |data: &SharedString| on_data(data.as_bytes()),
            on_grid,
        )
        .into_element();
    }
    ghostty_terminal()
        .key(generation.to_string())
        .component_ref(&state.terminal)
        .renderer(TerminalRendererMode::Canvas)
        .theme(TerminalThemeName::Auto)
        .font_family(FONT)
        .font_size(px(FONT_SIZE))
        .line_height(px(LINE_HEIGHT))
        .padding(px(0.0))
        .auto_detect_links(false)
        .clipboard_write(move || {
            cfg!(target_os = "macos")
                && state.selected.with(|selected| {
                    selected
                        .as_ref()
                        .is_some_and(|target| matches!(target.host, Host::Ssh(_)))
                })
        })
        .on_clipboard_write(move |text: &SharedString| {
            if state.generation.get_untracked() == generation && state.attached.get_untracked() {
                drop(set_clipboard(text.to_string()));
            }
        })
        .w(width)
        .h(height)
        .flex_shrink(0.0)
        .on_data_bytes(move |bytes: &Vec<u8>| on_data(bytes))
        .when(terminal_tools::enabled(), |terminal| {
            terminal.on_context_menu(move |event: &GhosttyTerminalEvent| {
                if !input_blocked.get_untracked()
                    && let GhosttyTerminalEvent::ContextMenu(_, _, selection) = event
                {
                    terminal_tools::open_menu(state, generation, !selection.is_empty());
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
        px(state.cell_width * (f32::from(grid.cols) + extra))
    } else {
        px(LINE_HEIGHT * (f32::from(grid.rows) + extra))
    }
}
