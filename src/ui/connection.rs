use std::path::PathBuf;

use nsh_core::{element::input, prelude::*};

use crate::{
    core::{Catalog, Label, Listing},
    hosts::{DesktopPreferences, Host, Hosts},
    wire::{Endpoint, local_core_executable, start_local_core},
};

use super::{
    Font, TerminalTarget, Typography, WindowState, colors, recovery::Retry, settings,
    title_bar_height,
};

#[cfg(all(feature = "mobile", target_vendor = "apple"))]
use crate::wire::mobile::{confirm_host_key, probe_host, public_key, ssh_target_valid};

#[derive(Clone)]
pub(super) struct Machine {
    pub host: Host,
    pub endpoint: Option<Endpoint>,
    pub listing: Signal<Listing>,
    catalog: Stored<Option<Catalog>>,
    retry: Stored<Retry>,
}

impl Machine {
    fn new(host: Host, endpoint: Result<Endpoint, String>) -> Self {
        let mut listing = Listing::default();
        let (endpoint, catalog) = match endpoint {
            Ok(endpoint) => {
                let catalog = Catalog::start(&settings().runtime, endpoint.clone());
                (Some(endpoint), Some(catalog))
            }
            Err(error) => {
                listing.notice = Some(error);
                (None, None)
            }
        };
        Self {
            host,
            endpoint,
            listing: signal_with(listing, SignalEquals::Never),
            catalog: stored(catalog),
            retry: stored(Retry::default()),
        }
    }

    pub(super) fn edit_label(
        &self,
        target: &TerminalTarget,
        label: Label,
    ) -> Result<tokio::sync::oneshot::Receiver<Result<(), String>>, String> {
        self.catalog.with(|catalog| {
            catalog.as_ref().ok_or("Disconnected")?.label(
                target.address.clone(),
                target.identity.clone(),
                label,
            )
        })
    }

    pub(super) fn label(&self) -> String {
        match &self.host {
            Host::Local if cfg!(target_os = "macos") => "This Mac".into(),
            Host::Local => "This computer".into(),
            Host::Ssh(address) => address.clone(),
        }
    }
}

impl PartialEq for Machine {
    fn eq(&self, other: &Self) -> bool {
        self.host == other.host && self.listing == other.listing
    }
}

impl Eq for Machine {}

#[derive(Clone, Copy)]
pub(super) struct ConnectionSetup {
    owner: Owner,
    saved: Stored<Hosts>,
    pending_pick: Stored<Option<Host>>,
    save_error: Stored<Option<String>>,
    pub(super) machines: Signal<Vec<Machine>>,
    pub(super) active: Signal<Host>,
    pub(super) editing_ssh: Signal<bool>,
    address: Signal<String>,
    local_start: Signal<Option<LocalStart>>,
    local_generation: Stored<u64>,
    #[cfg(all(feature = "mobile", target_vendor = "apple"))]
    probe: Stored<Option<tokio::task::AbortHandle>>,
    #[cfg(all(feature = "mobile", target_vendor = "apple"))]
    probing: Signal<bool>,
    #[cfg(all(feature = "mobile", target_vendor = "apple"))]
    mobile_notice: Signal<String>,
}

#[derive(Clone, PartialEq, Eq)]
enum LocalStart {
    Checking,
    Available(PathBuf),
    Missing,
    Starting,
}

impl ConnectionSetup {
    pub(super) fn new(explicit: Option<Endpoint>) -> Self {
        let saved = settings().saved.clone();
        let default_local = || Endpoint::local_default().map_err(|error| error.to_string());
        let (local, explicit_host) = match explicit {
            Some(endpoint @ Endpoint::Local(_)) => (Ok(endpoint), Some(Host::Local)),
            Some(Endpoint::Ssh(address)) => (default_local(), Some(Host::Ssh(address))),
            None => (default_local(), None),
        };
        let mut machines = if settings().frontend.is_mobile() {
            Vec::new()
        } else {
            vec![Machine::new(Host::Local, local)]
        };
        for address in saved.ssh.iter().cloned().chain(
            explicit_host
                .iter()
                .chain(saved.last.iter())
                .filter_map(|host| match host {
                    Host::Ssh(address) => Some(address.clone()),
                    Host::Local => None,
                }),
        ) {
            let host = Host::Ssh(address.clone());
            if !machines.iter().any(|machine| machine.host == host) {
                machines.push(Machine::new(host, Ok(Endpoint::Ssh(address))));
            }
        }
        let active = explicit_host
            .clone()
            .or_else(|| saved.last.clone())
            .unwrap_or(Host::Local);
        Self {
            owner: Owner::current(),
            saved: stored(saved),
            pending_pick: stored(explicit_host),
            save_error: stored(None),
            machines: signal(machines),
            active: signal(active),
            editing_ssh: signal(false),
            address: signal(String::new()),
            local_start: signal(None),
            local_generation: stored(0),
            #[cfg(all(feature = "mobile", target_vendor = "apple"))]
            probe: stored(None),
            #[cfg(all(feature = "mobile", target_vendor = "apple"))]
            probing: signal(false),
            #[cfg(all(feature = "mobile", target_vendor = "apple"))]
            mobile_notice: signal(String::new()),
        }
    }

    pub(super) fn desktop(self) -> (DesktopPreferences, Option<TerminalTarget>) {
        if settings().frontend.is_tui() {
            return Default::default();
        }
        self.saved.with(|saved| {
            let target = saved.terminal.as_ref().filter(|target| {
                super::terminal_tools::enabled()
                    && settings().endpoint.is_none()
                    && target.identity.known()
                    && saved.last.as_ref() == Some(&target.host)
            });
            (saved.desktop.clone().unwrap_or_default(), target.cloned())
        })
    }

    pub(super) fn set_appearance(self, appearance: nsh_core::platform::Appearance) {
        set_color_scheme(appearance);
        if let Err(e) = self.saved.with(|saved| saved.save_appearance(appearance)) {
            self.save_error
                .replace(Some(format!("Couldn’t save appearance ({e})")));
        }
    }

    pub(super) fn save_desktop(self, value: DesktopPreferences) {
        if let Err(e) = self.saved.with(|saved| saved.save_desktop(value)) {
            self.save_error
                .replace(Some(format!("Couldn’t save window settings ({e})")));
        }
    }

    pub(super) fn save_terminal(self, target: &TerminalTarget) {
        if super::terminal_tools::enabled()
            && settings().endpoint.is_none()
            && let Err(e) = self.saved.with(|saved| saved.save_terminal(target))
        {
            self.save_error
                .replace(Some(format!("Couldn’t save terminal selection ({e})")));
        }
    }

    pub(super) fn machine(self, host: &Host) -> Option<Machine> {
        self.machines.with_untracked(|machines| {
            machines
                .iter()
                .find(|machine| &machine.host == host)
                .cloned()
        })
    }

    pub(super) fn update(self, state: WindowState) {
        for machine in self.machines.get_untracked() {
            if machine.retry.with(Retry::ready) {
                self.retry(&machine.host);
                continue;
            }
            let Some(listing) = machine
                .catalog
                .with(|catalog| catalog.as_mut().and_then(Catalog::updated))
            else {
                continue;
            };
            let was_connected = machine.listing.with_untracked(|list| list.connected);
            let connected = listing.connected;
            let failed = listing.notice.is_some();
            if connected
                && let Some(target) = state.selected.get_untracked()
                && target.host == machine.host
                // A new launch's reply can precede its catalog event.
                && (target.identity.core_id != listing.core_id
                    || (listing.terminals.contains_key(&target.address)
                        && listing.live(&target.address, &target.identity).is_none()))
            {
                state.detach("The terminal changed. Select it again.");
            }
            machine.listing.set(listing);
            if connected && !was_connected {
                machine.retry.replace(Retry::default());
                let chosen = self.pending_pick.with(|pending| {
                    if pending.as_ref() == Some(&machine.host) {
                        pending.take();
                        true
                    } else {
                        false
                    }
                });
                if chosen {
                    self.active.set(machine.host.clone());
                }
                self.save_connection(&machine, chosen);
            } else if !connected {
                if failed
                    && (was_connected
                        || machine.retry.get().active()
                        || state.has_selection_on(&machine.host) && state.recovery.get().active())
                {
                    let reason = machine
                        .listing
                        .with_untracked(|l| l.notice.clone().unwrap_or_default());
                    let retry = machine.retry.with(|r| r.schedule(&reason));
                    if state.has_selection_on(&machine.host) {
                        if !retry {
                            state.detach(&reason);
                        } else if was_connected {
                            state.recover(&reason);
                        }
                    }
                    if retry {
                        continue;
                    }
                    machine.retry.replace(Retry::default());
                }
                if failed
                    && machine.host == Host::Local
                    && self.local_start.with_untracked(Option::is_none)
                {
                    self.check_local_start();
                }
            }
        }
        if let Some(error) = self.save_error.with(Option::take) {
            state.notice.set(error);
        }
    }

    pub(super) fn pick(self, host: Host) {
        let Some(machine) = self.machine(&host) else {
            return;
        };
        if machine.listing.with_untracked(|listing| listing.connected) {
            self.active.set(host);
            self.pending_pick.replace(None);
            self.save_connection(&machine, true);
        } else {
            self.pending_pick.replace(Some(host));
        }
    }

    fn save_connection(self, machine: &Machine, chosen: bool) {
        let Some(endpoint) = &machine.endpoint else {
            return;
        };
        let result = self.saved.with(|saved| match (&machine.host, chosen) {
            (Host::Local, true) if Endpoint::local_default().ok().as_ref() == Some(endpoint) => {
                saved.remember(Host::Local)
            }
            (Host::Ssh(address), true) => saved.remember(Host::Ssh(address.clone())),
            (Host::Ssh(address), false) => saved.learn(address.clone()),
            (Host::Local, _) => Ok(()),
        });
        if let Err(error) = result {
            self.save_error
                .replace(Some(format!("Couldn’t save this connection ({error})")));
        }
    }

    pub(super) fn retry(self, host: &Host) {
        let Some(machine) = self.machine(host) else {
            return;
        };
        if !machine
            .listing
            .with_untracked(|listing| !listing.connected && listing.notice.is_some())
        {
            return;
        }
        let Some(endpoint) = machine.endpoint.clone() else {
            return;
        };
        if *host == Host::Local {
            self.local_generation
                .with(|generation| *generation = generation.wrapping_add(1));
            self.local_start.set(None);
        }
        if machine.retry.get().at_pending() {
            machine.retry.replace(Retry::default());
        }
        Self::open_catalog(machine, endpoint);
    }

    fn open_catalog(machine: Machine, endpoint: Endpoint) {
        machine.listing.set(Listing::default());
        machine
            .catalog
            .replace(Some(Catalog::start(&settings().runtime, endpoint)));
    }

    #[cfg(feature = "mobile")]
    pub(super) fn suspend_remote(self) {
        for machine in self.machines.get_untracked() {
            machine.retry.replace(Retry::default());
            machine.catalog.replace(None);
            machine.listing.set(Listing::default());
        }
    }

    #[cfg(feature = "mobile")]
    pub(super) fn resume_remote(self) {
        for machine in self.machines.get_untracked() {
            if let Some(endpoint) = machine.endpoint.clone() {
                Self::open_catalog(machine, endpoint);
            }
        }
    }

    #[cfg(feature = "mobile")]
    pub(super) fn retry_remote(self) {
        for machine in self.machines.get_untracked() {
            self.retry(&machine.host);
        }
    }

    pub(super) fn status_for(self, machine: &Machine) -> &'static str {
        machine.listing.with(|listing| {
            if listing.connected {
                "Connected"
            } else if machine.host == Host::Local
                && self.local_start.get() == Some(LocalStart::Starting)
            {
                "Starting…"
            } else if listing.notice.is_some() {
                "Couldn’t connect"
            } else {
                "Connecting…"
            }
        })
    }

    pub(super) fn action_for(
        self,
        machine: &Machine,
    ) -> Option<(&'static str, impl Fn() + 'static)> {
        if machine.endpoint.is_none()
            || !machine
                .listing
                .with(|listing| !listing.connected && listing.notice.is_some())
        {
            return None;
        }
        let local_start = if machine.host == Host::Local {
            self.local_start.get()
        } else {
            None
        };
        let label = match &local_start {
            Some(LocalStart::Checking | LocalStart::Starting) => return None,
            Some(LocalStart::Available(_)) => "Start hc",
            Some(LocalStart::Missing) => "Install Herdr Core",
            None => "Reconnect",
        };
        let host = machine.host.clone();
        Some((label, move || match local_start {
            Some(LocalStart::Available(_)) => self.start_here(),
            Some(LocalStart::Missing) => {
                let opening = open_url("https://github.com/herdrdev/herdr-core#install");
                self.await_result(async move {
                    opening.await;
                });
            }
            _ => self.retry(&host),
        }))
    }

    pub(super) fn edit_ssh(self, address: String) {
        #[cfg(all(feature = "mobile", target_vendor = "apple"))]
        self.reset_host_check();
        self.address.set(address);
        self.editing_ssh.set(true);
    }

    pub(super) fn forget(self, state: WindowState, host: &Host) {
        let Host::Ssh(address) = host else {
            return;
        };
        let Some(machine) = self.machine(host) else {
            return;
        };
        let saved_last = match self.saved.with(|saved| {
            saved.forget(address)?;
            Ok::<_, std::io::Error>(saved.last.clone())
        }) {
            Ok(last) => last,
            Err(error) => {
                state
                    .notice
                    .set(format!("Couldn’t forget {address} ({error})"));
                return;
            }
        };
        self.pending_pick.with(|pending| {
            if pending.as_ref() == Some(host) {
                pending.take();
            }
        });
        machine.catalog.replace(None);
        self.machines.update(|machines| {
            machines.retain(|machine| &machine.host != host);
        });
        machine.listing.set(Listing::default());
        if self.active.with_untracked(|active| active == host) {
            let fallback = self.machines.with_untracked(|machines| {
                let mut connected = machines
                    .iter()
                    .filter(|machine| machine.listing.with_untracked(|listing| listing.connected));
                connected
                    .clone()
                    .find(|machine| Some(&machine.host) == saved_last.as_ref())
                    .or_else(|| connected.next())
                    .map(|machine| machine.host.clone())
                    .unwrap_or(Host::Local)
            });
            self.active.set(fallback);
        }
        state.forget_host(host);
    }

    fn add_ssh(self, address: String) {
        let host = Host::Ssh(address.clone());
        if self.machine(&host).is_some() {
            self.retry(&host);
        } else {
            let machine = self
                .owner
                .run(|| Machine::new(host.clone(), Ok(Endpoint::Ssh(address))));
            self.machines.update(|machines| machines.push(machine));
        }
        self.pick(host);
        self.editing_ssh.set(false);
    }

    #[cfg(all(feature = "mobile", target_vendor = "apple"))]
    fn reset_host_check(self) {
        if let Some(probe) = self.probe.replace(None) {
            probe.abort();
        }
        self.probing.set(false);
        self.mobile_notice.set(String::new());
    }

    #[cfg(all(feature = "mobile", target_vendor = "apple"))]
    fn check_host(self, address: &str) {
        if self.probing.get_untracked() {
            return;
        }
        let address = address.trim().to_owned();
        if !ssh_target_valid(&address) {
            self.mobile_notice
                .set("Enter an SSH address like user@host".into());
            return;
        }
        self.probing.set(true);
        self.mobile_notice.set("Connecting…".into());
        let host = address.clone();
        let task = settings()
            .runtime
            .spawn(async move { probe_host(&host).await });
        let check_id = task.id();
        self.probe.replace(Some(task.abort_handle()));
        self.await_result(async move {
            let Ok(result) = task.await else {
                return;
            };
            let is_current = || {
                self.probe
                    .with(|probe| probe.as_ref().is_some_and(|probe| probe.id() == check_id))
            };
            if !is_current() {
                return;
            }
            let result = match result {
                Ok(Some(key)) => {
                    dismiss_keyboard();
                    let answer = nsh_base::alert_dialog()
                        .title(format!("Verify {address}"))
                        .description(format!(
                            "Compare this fingerprint with the one on your SSH host.\n\n{}",
                            key.fingerprint
                        ))
                        .cancel("cancel", "Cancel")
                        .action("trust", "Trust & Connect")
                        .show()
                        .await;
                    if !is_current()
                        || !answer.is_ok_and(|reply| reply.action.as_deref() == Some("trust"))
                    {
                        if is_current() {
                            self.reset_host_check();
                        }
                        return;
                    }
                    settings()
                        .runtime
                        .spawn_blocking(move || confirm_host_key(&key))
                        .await
                        .unwrap_or_else(|error| Err(error.to_string()))
                }
                Ok(None) => Ok(()),
                Err(error) => Err(error),
            };
            if !is_current() {
                return;
            }
            self.probe.replace(None);
            self.probing.set(false);
            self.mobile_notice.set(String::new());
            match result {
                Ok(()) => self.add_ssh(address),
                Err(error) => self.mobile_notice.set(error),
            }
        });
    }

    #[cfg(all(feature = "mobile", target_vendor = "apple"))]
    fn copy_public_key(self) {
        let task = settings().runtime.spawn_blocking(public_key);
        self.await_result(async move {
            let result = task.await.unwrap_or_else(|error| Err(error.to_string()));
            if !self.editing_ssh.get_untracked() {
                return;
            }
            match result {
                Ok(key) => {
                    set_clipboard_text(key).await;
                    self.mobile_notice
                        .set("Add this public key to your SSH account on the host.".into());
                }
                Err(error) => self.mobile_notice.set(error),
            }
        });
    }

    pub(super) fn await_result(self, future: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(future);
        });
    }

    fn check_local_start(self) {
        self.local_start.set(Some(LocalStart::Checking));
        let generation = self.local_generation.with(|current| *current);
        let task = settings().runtime.spawn(local_core_executable());
        self.await_result(async move {
            let result = task.await;
            if self.local_generation.with(|current| *current) == generation {
                self.local_start.set(Some(match result {
                    Ok(Ok(path)) => LocalStart::Available(path),
                    _ => LocalStart::Missing,
                }));
            }
        });
    }

    fn start_here(self) {
        let Some(LocalStart::Available(executable)) = self.local_start.get_untracked() else {
            return;
        };
        let Some(machine) = self.machine(&Host::Local) else {
            return;
        };
        let Some(Endpoint::Local(socket)) = machine.endpoint else {
            return;
        };
        self.local_start.set(Some(LocalStart::Starting));
        let generation = self.local_generation.with(|current| *current);
        let start = executable.clone();
        let task = settings()
            .runtime
            .spawn(async move { start_local_core(&start, &socket).await });
        self.await_result(async move {
            let result = task
                .await
                .unwrap_or_else(|error| Err(format!("Couldn’t start Herdr Core ({error})")));
            if self.local_generation.with(|current| *current) != generation {
                return;
            }
            match result {
                Ok(()) => self.retry(&Host::Local),
                Err(error) => {
                    machine
                        .listing
                        .update(|listing| listing.notice = Some(error));
                    self.local_start
                        .set(Some(LocalStart::Available(executable)));
                }
            }
        });
    }
}

pub(super) fn panel(state: WindowState) -> impl IntoElement {
    let setup = state.setup;
    let mobile = settings().frontend.is_mobile();
    let submit = move |address: &str| {
        #[cfg(all(feature = "mobile", target_vendor = "apple"))]
        if mobile {
            setup.check_host(address);
            return;
        }
        let address = address.trim();
        if !address.is_empty() {
            setup.add_ssh(address.to_owned());
            state.focus_terminal();
        }
    };
    let cancel = move || {
        #[cfg(all(feature = "mobile", target_vendor = "apple"))]
        if mobile {
            setup.reset_host_check();
        }
        setup.editing_ssh.set(false);
        if !mobile {
            state.focus_terminal();
        }
    };
    let address = input()
        .label("SSH address")
        .value(move || setup.address.get())
        .placeholder(if mobile {
            "user@host"
        } else {
            "SSH alias or user@host"
        })
        .auto_focus(true)
        .on_change(move |text: &str| {
            #[cfg(all(feature = "mobile", target_vendor = "apple"))]
            if mobile {
                setup.reset_host_check();
            }
            setup.address.set(text.to_owned());
        })
        .on_submit(submit)
        .on_key_press(move |key: &str| {
            if key == "Escape" {
                cancel();
            }
        })
        .h(px(if mobile { 44.0 } else { 38.0 }))
        .px(px(10.0))
        .rounded(px(7.0))
        .placeholder_color(|| color(colors::MUTED))
        .caret_color(|| color(colors::ACCENT))
        .selection_color(|| color(colors::SELECTED))
        .bg(colors::FIELD)
        .typography(Font::Body)
        .text_color(colors::TEXT);
    let address = if mobile {
        address
            .auto_correct(false)
            .auto_capitalize(AutoCapitalize::None)
    } else {
        address
    };
    let connect_disabled = move || {
        #[cfg(all(feature = "mobile", target_vendor = "apple"))]
        if mobile && setup.probing.get() {
            return true;
        }
        setup.address.with(|address| address.trim().is_empty())
    };
    let actions = view().flex_row().flex_wrap().justify_end().gap(px(8.0));
    #[cfg(all(feature = "mobile", target_vendor = "apple"))]
    let actions = actions.child(mobile.then(|| {
        action("Copy SSH Key", move || setup.copy_public_key())
            .disabled(move || setup.probing.get())
    }));
    let form = view()
        .w_full()
        .max_w(px(320.0))
        .flex_col()
        .gap(px(10.0))
        .child(
            text("Connect over SSH")
                .typography(Font::Heading)
                .text_color(colors::TEXT),
        )
        .child(address);
    #[cfg(all(feature = "mobile", target_vendor = "apple"))]
    let form = form.child(when(
        move || mobile && !setup.mobile_notice.get().is_empty(),
        move || {
            text(move || setup.mobile_notice.get())
                .typography(Font::Secondary)
                .text_color(colors::SECONDARY)
        },
    ));
    view()
        .absolute()
        .inset_0()
        .pt(title_bar_height)
        .px(px(24.0))
        .items_center()
        .justify_center()
        .bg(colors::PANEL)
        .child(
            form.child(
                actions.child(action("Cancel", cancel)).child(
                    action("Connect", move || submit(&setup.address.get_untracked()))
                        .disabled(connect_disabled),
                ),
            ),
        )
}

fn action(label: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .role(AccessibilityRole::Button)
        .label(label)
        .focusable(true)
        .on_press(press)
        .h(px(if settings().frontend.is_mobile() {
            44.0
        } else {
            34.0
        }))
        .px(px(11.0))
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .bg(colors::CONTROL)
        .hover(|style| style.bg(colors::HOVER))
        .focus_visible(|style| style.bg(colors::FOCUS))
        .child(
            text(label)
                .typography(Font::Action)
                .text_color(colors::TEXT),
        )
}
