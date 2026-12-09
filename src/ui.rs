mod activity;
mod connection;
mod sidebar;

use std::{
    collections::{BTreeMap, HashSet},
    sync::OnceLock,
    time::{Duration, Instant},
};

use nsh_core::{
    desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::{
        MenuItem, OpenChange, popup_menu_at, quit, title_bar, window as app_window,
    },
    keymap::When,
    prelude::*,
};
use nsh_ghostty::{
    GhosttyTerminal, GhosttyTerminalApi, GhosttyTerminalEvent, TerminalRendererMode,
    TerminalThemeName, ghostty_terminal, painter::format_font_css,
};
use tokio::{runtime::Handle, sync::oneshot};

use self::{connection::ConnectionSetup, sidebar::terminal_sidebar};

use crate::{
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
const FONT: &str = "Menlo";
const FONT_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 18.0;
const UPDATE_PERIOD: Duration = Duration::from_millis(12);
const GRID_TIMEOUT: Duration = Duration::from_secs(2);
static SETTINGS: OnceLock<(Handle, Option<Endpoint>)> = OnceLock::new();

pub fn configure(runtime: Handle, endpoint: Option<Endpoint>) {
    let _ = SETTINGS.set((runtime, endpoint));
}

fn settings() -> &'static (Handle, Option<Endpoint>) {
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
    let feeding = signal(false);
    let mut bar = TitleBarOptions::default();
    bar.style = TitleBarStyle::Hidden;
    bar.height = Some(px(TITLE_BAR_HEIGHT));
    let mut attributes = WindowAttributes::default();
    attributes.title_bar = Some(bar);
    app_window()
        .id("main")
        .title("hcview")
        .attributes(attributes)
        .default_size(Size::new(px(DEFAULT_WINDOW_WIDTH), px(652.0)))
        .on_open_change(|change: &OpenChange| {
            if !change.open {
                quit();
            }
        })
        .content(move || {
            client_window()
                .on_feeding(move |active: &bool| feeding.set(*active))
                .feeding(feeding)
        })
}

#[derive(Clone, Copy, PartialEq, Props)]
struct WindowProps {
    feeding: Prop<bool>,
}

struct Viewer {
    attachment: Attachment,
    grid_wait: Option<(Grid, Instant)>,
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

#[derive(Clone, Copy)]
struct WindowState {
    setup: ConnectionSetup,
    collapsed_hosts: Signal<HashSet<Host>>,
    menu_open: Signal<bool>,
    viewer: Stored<Option<Viewer>>,
    pending_launch: Stored<Option<PendingLaunch>>,
    launching: Signal<bool>,
    terminal: ComponentRef<GhosttyTerminal>,
    terminal_generation: Stored<Option<u64>>,
    selected: Signal<Option<TerminalTarget>>,
    screen_grid: Signal<Option<Grid>>,
    viewport: Signal<Option<Grid>>,
    cell_width: f32,
    attached: Signal<bool>,
    notice: Signal<String>,
    generation: Signal<u64>,
}

impl WindowState {
    fn attach(self, target: TerminalTarget) {
        if self.selected.get_untracked().as_ref() == Some(&target) {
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
        self.start_attachment(target);
    }

    fn start_attachment(self, target: TerminalTarget) {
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
            attachment: Attachment::start(&settings().0, endpoint, target.address, grid),
            grid_wait: Some((grid, Instant::now() + GRID_TIMEOUT)),
        }));
    }

    fn detach_host(self, host: &Host) {
        if self.has_selection_on(host) {
            self.detach("Terminal connection closed");
        }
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
            outcome: start_shell(&settings().0, endpoint, grid),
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
                self.start_attachment(TerminalTarget {
                    host,
                    address: terminal.address,
                });
                return true;
            }
            Ok(terminal) => self.notice.set(format!("Started {}", terminal.label())),
            Err(error) => self.notice.set(error),
        }
        false
    }

    fn update(self, cx: Scope<FeedEvent>) {
        self.setup.update(self);
        if self.update_launch()
            || self.terminal_generation.get() != Some(self.generation.get_untracked())
        {
            return;
        }
        let Some(api) = self.terminal.api::<GhosttyTerminalApi>() else {
            return;
        };
        let updates = self.viewer.with(|viewer| {
            let Some(viewer) = viewer else { return Ok(()) };
            if let Some((grid, deadline)) = viewer.grid_wait {
                if api.cols() != u32::from(grid.cols) || api.rows() != u32::from(grid.rows) {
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
                        if !self.setup.editing_ssh.get_untracked() {
                            api.focus();
                        }
                    }
                    Ok(ViewerEvent::Output(bytes)) => {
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
            self.detach(&error);
        }
    }

    fn focus_terminal(self) {
        if !self.setup.editing_ssh.get_untracked()
            && self.attached.get_untracked()
            && let Some(api) = self.terminal.api::<GhosttyTerminalApi>()
        {
            api.focus();
        }
    }

    fn measured_viewport(self) -> Grid {
        self.viewport
            .get()
            .expect("viewport measured before attaching")
    }
}

#[component]
fn ClientWindow(props: WindowProps, cx: Scope<FeedEvent>) -> impl IntoElement {
    let setup = ConnectionSetup::new(settings().1.clone());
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
        viewer: stored(None),
        pending_launch: stored(None),
        launching: signal(false),
        terminal: component_ref::<GhosttyTerminal>(),
        terminal_generation: stored(None),
        selected: signal(None),
        screen_grid: signal(None),
        viewport: signal(None),
        cell_width,
        attached: signal(false),
        notice: signal(String::new()),
        generation: signal(0),
    };
    let prefers_sidebar_open = signal(true);
    let preferred_sidebar_width = signal(DEFAULT_SIDEBAR_WIDTH);
    let window_width = signal(DEFAULT_WINDOW_WIDTH);
    let sidebar_fits =
        computed(move || window_width.get() >= MIN_SIDEBAR_WIDTH + MIN_TERMINAL_WIDTH);
    let sidebar_open = computed(move || sidebar_fits.get() && prefers_sidebar_open.get());
    let max_sidebar_width =
        computed(move || (window_width.get() - MIN_TERMINAL_WIDTH).max(MIN_SIDEBAR_WIDTH));
    let sidebar_width =
        computed(move || preferred_sidebar_width.get().min(max_sidebar_width.get()));
    let menu_open = state.menu_open;
    let input_blocked = computed(move || menu_open.get() || setup.editing_ssh.get());
    let picker_anchor = element_ref();
    set_interval(UPDATE_PERIOD, move || state.update(cx));

    let open_terminals = move || open_terminal_menu(state, picker_anchor, menu_open);
    let press_sidebar_button = move || {
        if setup.editing_ssh.get_untracked() {
            return;
        }
        if sidebar_fits.get_untracked() {
            prefers_sidebar_open.update(|open| *open = !*open);
            state.focus_terminal();
        } else {
            open_terminals();
        }
    };
    let shortcuts = KeyOptions {
        when: When::Always,
        over_focused: true,
        ..Default::default()
    };
    on_key_with("mod+n", shortcuts, move |_| {
        if !input_blocked.get_untracked() {
            let host = state
                .selected
                .get_untracked()
                .map_or_else(|| setup.active.get_untracked(), |target| target.host);
            state.launch(host);
        }
    });
    on_key_with("mod+k", shortcuts, move |_| {
        if !input_blocked.get_untracked() {
            open_terminals();
        }
    });
    effect(move || {
        if input_blocked.get() {
            return;
        }
        on_key_with("mod+c", shortcuts, move |_| {
            if let Some(api) = state.terminal.api::<GhosttyTerminalApi>() {
                let selection = api.selection_text();
                if !selection.is_empty() {
                    let write = set_clipboard(selection);
                    spawn(async move {
                        write.await;
                    });
                }
            }
        });
        on_key_with("mod+v", shortcuts, move |_| {
            if !state.attached.get_untracked() {
                return;
            }
            let generation = state.generation.get_untracked();
            let clip = clipboard_string();
            spawn(async move {
                let text = clip.await;
                if let Some(api) = state.terminal.api::<GhosttyTerminalApi>()
                    && state.attached.get_untracked()
                    && state.generation.get_untracked() == generation
                {
                    api.paste(text);
                }
            });
        });
    });

    view()
        .relative()
        .flex_1()
        .flex_row()
        .bg(color(22, 25, 34))
        .on_layout(move |bounds: &Bounds<Points>| window_width.set(bounds.size.width.0))
        .child(when(sidebar_open, move || {
            terminal_sidebar(
                state,
                sidebar_width,
                max_sidebar_width,
                preferred_sidebar_width,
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
        .child(window_header(
            sidebar_open,
            sidebar_fits,
            sidebar_width,
            picker_anchor,
            setup.editing_ssh,
            press_sidebar_button,
        ))
}

fn title_bar_height() -> Points {
    title_bar().top.max(px(TITLE_BAR_HEIGHT))
}

fn window_header(
    sidebar_open: Memo<bool>,
    sidebar_fits: Memo<bool>,
    sidebar_width: Memo<f32>,
    picker_anchor: ElementRef,
    editing_ssh: Signal<bool>,
    on_press: impl Fn() + Copy + 'static,
) -> View {
    let stroke = color(156, 168, 187);
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .h(title_bar_height)
        .flex_row()
        .items_center()
        .pl(move || {
            let leading = title_bar().left + px(8.0);
            if sidebar_open.get() {
                px(sidebar_width.get()
                    - SIDEBAR_BORDER_WIDTH
                    - SIDEBAR_RIGHT_INSET
                    - SIDEBAR_BUTTON_WIDTH)
                .max(leading)
            } else {
                leading
            }
        })
        .window_drag(true)
        .child(when(
            move || !editing_ssh.get(),
            move || {
                view()
                    .element_ref(&picker_anchor)
                    .role(AccessibilityRole::Button)
                    .label(move || {
                        if !sidebar_fits.get() {
                            "Choose Terminal"
                        } else if sidebar_open.get() {
                            "Hide Sidebar"
                        } else {
                            "Show Sidebar"
                        }
                    })
                    .focusable(true)
                    .window_drag(false)
                    .on_press(on_press)
                    .size(px(SIDEBAR_BUTTON_WIDTH))
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .hover(|style| style.bg(color(44, 54, 70)))
                    .focus_visible(|style| style.bg(color(59, 73, 96)))
                    .child(
                        view()
                            .w(px(15.0))
                            .h(px(12.0))
                            .rounded(px(3.0))
                            .border(px(1.0))
                            .border_color(stroke)
                            .child(view().ml(px(4.0)).w(px(1.0)).h_full().bg(stroke)),
                    )
            },
        ))
}

fn terminal_panel(
    state: WindowState,
    feeding: Prop<bool>,
    input_blocked: Memo<bool>,
    sidebar_open: Memo<bool>,
) -> impl IntoElement {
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
                                        return "Press ⌘K to choose a terminal";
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
                                .text_color(color(188, 198, 211)),
                            )
                    },
                )),
        )
        .child(
            view().min_h(px(23.0)).flex_row().items_center().child(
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
                .text_size(px(12.0))
                .text_color(color(181, 192, 208)),
            ),
        )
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

fn open_terminal_menu(state: WindowState, anchor: ElementRef, open: Signal<bool>) {
    if open.get_untracked() || state.setup.editing_ssh.get_untracked() {
        return;
    }
    open.set(true);
    let generation = state.generation.get_untracked();
    let location = anchor.measure();
    spawn(async move {
        if let Some(location) = location.await {
            let current = state.selected.get_untracked();
            let attached = state.attached.get_untracked();
            let machines = state.setup.machines.get_untracked();
            let multiple_machines = machines.len() > 1;
            let mut items = Vec::new();
            for machine in machines {
                let mut children = machine.listing.with_untracked(|list| {
                    if !list.connected {
                        return Vec::new();
                    }
                    terminal_choices(list)
                        .map(|(terminal, name)| {
                            let target = TerminalTarget {
                                host: machine.host.clone(),
                                address: terminal.address.clone(),
                            };
                            MenuItem::new(name)
                                .checked(attached && current.as_ref() == Some(&target))
                                .on_select(move || state.attach(target.clone()))
                        })
                        .collect::<Vec<_>>()
                });
                if machine.listing.with_untracked(|list| list.connected) {
                    let host = machine.host.clone();
                    if !children.is_empty() {
                        children.push(MenuItem::separator());
                    }
                    children.push(
                        MenuItem::new("New Terminal")
                            .disabled(state.launching.get_untracked())
                            .on_select(move || state.launch(host.clone())),
                    );
                } else if let Some((label, action)) = state.setup.action_for(&machine) {
                    children.push(MenuItem::new(label).on_select(action));
                } else {
                    children.push(MenuItem::new(state.setup.status_for(&machine)).disabled(true));
                }
                if matches!(&machine.host, Host::Ssh(_)) {
                    let host = machine.host.clone();
                    children.push(MenuItem::separator());
                    children.push(
                        MenuItem::new("Forget Machine")
                            .on_select(move || state.setup.forget(state, &host)),
                    );
                }
                if multiple_machines {
                    items.push(MenuItem::submenu(machine.label(), children));
                } else {
                    items.extend(children);
                }
            }
            if !items.is_empty() {
                items.push(MenuItem::separator());
            }
            items.push(MenuItem::new("Connect over SSH…").on_select(move || {
                open.set(false);
                state.setup.edit_ssh(String::new());
            }));
            let position = point(
                location.page.x,
                location.page.y + location.frame.size.height,
            );
            popup_menu_at(items, position).await;
        }
        open.set(false);
        if state.generation.get_untracked() == generation {
            state.focus_terminal();
        }
    });
}

fn terminal_view(
    state: WindowState,
    feeding: Prop<bool>,
    input_blocked: Memo<bool>,
) -> impl IntoElement {
    // Each attachment gets its own native IME field. An emulator reset clears
    // Ghostty's text tracker but leaves the mounted input's old text intact.
    let generation = state.generation.get();
    ghostty_terminal()
        .key(generation.to_string())
        .component_ref(&state.terminal)
        .renderer(TerminalRendererMode::Canvas)
        .theme(TerminalThemeName::GhosttyDark)
        .font_family(FONT)
        .font_size(px(FONT_SIZE))
        .line_height(px(LINE_HEIGHT))
        .padding(px(0.0))
        .auto_detect_links(false)
        .clipboard_write(false)
        .w(move || pane_size(state, true))
        .h(move || pane_size(state, false))
        .flex_shrink(0.0)
        .on_data(move |data: &SharedString| {
            if state.generation.get_untracked() != generation {
                return;
            }
            let automatic = feeding.get_untracked();
            if !automatic && input_blocked.get_untracked() {
                return;
            }
            let bytes = data.as_bytes();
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
        })
        .on_resize(move |event: &GhosttyTerminalEvent| {
            if state.generation.get_untracked() == generation
                && let GhosttyTerminalEvent::Resize(cols, rows) = *event
            {
                state.terminal_generation.replace(Some(generation));
                state.command(ViewerCommand::Resize(Grid {
                    cols: cols as u16,
                    rows: rows as u16,
                }));
            }
        })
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

fn color(r: u8, g: u8, b: u8) -> Hsla {
    rgb(u32::from_be_bytes([0, r, g, b])).into()
}
