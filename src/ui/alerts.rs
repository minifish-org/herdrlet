//! Alerts follow reported agent state, never terminal output or window titles.
use super::*;
use activity::Activity;
use nsh_core::{
    element::desktop::current_window,
    notifications::{Notification, NotificationPermission},
};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Alert {
    target: TerminalTarget,
    event: u64,
    source: String,
    message: &'static str,
    activity: Activity,
}

impl Alert {
    fn from_terminal(
        host: &Host,
        machine: &str,
        core_id: &str,
        t: &Terminal,
    ) -> Option<(String, Self)> {
        let status = t.status.as_ref()?;
        let activity = Activity::for_terminal(t);
        let message = match activity {
            // Core also advances the turn on idle or cancellation.
            Activity::Done if status.state == "done" => "Turn complete",
            Activity::Blocked => match status.kind.as_deref() {
                Some("permission") => "Approval requested",
                Some("question") => "Answer needed",
                Some("auth") => "Sign in required",
                _ => "Needs attention",
            },
            Activity::Error => "Agent error",
            _ => return None,
        };
        let identity = t.identity(core_id);
        if !t.available() || !identity.known() {
            return None;
        }
        let target = TerminalTarget {
            host: host.clone(),
            address: t.address.clone(),
            identity,
        };
        // A press carries only this opaque id. A restarted process at the
        // same address, or a later request, must not match an old press.
        let mut hash = DefaultHasher::new();
        (&target, t.status_ms, message).hash(&mut hash);
        let id = format!("herdrlet-{:016x}", hash.finish());
        let host = machine.rsplit('@').next().unwrap_or(machine);
        let source = format!("{host} · {}", t.notification_name());
        Some((
            id,
            Self {
                target,
                event: t.status_event,
                source,
                message,
                activity,
            },
        ))
    }

    fn notification(&self, id: &str) -> Notification {
        let sound = if self.activity == Activity::Done {
            "Complete.wav"
        } else {
            "Needs-Input.wav"
        };
        Notification::new(id, &self.source, self.message).sound(sound)
    }

    fn viewing(&self, state: WindowState) -> bool {
        state
            .selected
            .with_untracked(|t| t.as_ref() == Some(&self.target))
            && state.attached.get_untracked()
            && state.view_focused()
            && state.viewer.with(|v| v.as_ref().is_some_and(|v| v.painted))
    }
}

pub(super) type Pending = Memo<BTreeMap<String, Alert>>;

pub(super) fn pending(setup: ConnectionSetup) -> Pending {
    computed(move || {
        let mut alerts = BTreeMap::new();
        setup.machines.with(|machines| {
            for machine in machines {
                machine.listing.with(|list| {
                    if list.connected {
                        let name = machine.label();
                        alerts.extend(list.terminals.values().filter_map(|t| {
                            Alert::from_terminal(&machine.host, &name, &list.core_id, t)
                        }));
                    }
                });
            }
        });
        alerts
    })
}

pub(super) fn host_count(alerts: Pending, host: &Host) -> usize {
    alerts.with(|all| all.values().filter(|a| &a.target.host == host).count())
}

fn open(state: WindowState, id: &str) {
    if state.setup.editing_ssh.get_untracked() || state.launching.get_untracked() {
        return;
    }
    let Some(target) = state
        .alerts
        .with_untracked(|all| all.get(id).map(|a| a.target.clone()))
    else {
        return;
    };
    if state.selected.get_untracked().as_ref() == Some(&target) && state.attached.get_untracked() {
        state.attach(target);
    } else {
        state.choose(target, AttachMode::Observe);
    }
}

fn mac_notifications(state: WindowState) {
    let window = current_window();
    let pressed = signal(None);
    spawn(async move {
        loop {
            let id = next_notification_press().await;
            window.focus();
            // An explicit click takes precedence over restoring the last terminal.
            state.initial_target.replace(None);
            pressed.set(Some(id));
        }
    });
    // A cold-start press can precede the catalog and the first layout.
    effect(move || {
        if let Some(id) = pressed.get()
            && state.viewport.get().is_some()
            && (state.alerts.with(|all| all.contains_key(&id)) || state.generation.get() != 0)
        {
            pressed.set(None);
            open(state, &id);
        }
    });
}

pub(super) fn install(state: WindowState) -> Signal<Option<String>> {
    let mac = cfg!(target_os = "macos") && !settings().frontend.is_tui();
    if mac {
        mac_notifications(state);
    }
    let banner = signal(None);
    let previous = stored(BTreeMap::<String, u64>::new());
    effect(move || {
        let current = state.alerts.get();
        let old = previous.replace(
            current
                .iter()
                .map(|(id, a)| (id.clone(), a.event))
                .collect(),
        );
        if mac {
            set_badge(current.len() as u32);
            for id in old.keys().filter(|id| !current.contains_key(*id)) {
                close_notification(id);
            }
        }
        if banner.with_untracked(|b| b.as_ref().is_some_and(|id| !current.contains_key(id))) {
            banner.set(None);
        }
        for (id, alert) in current {
            if alert.event == 0 || old.get(&id) == Some(&alert.event) || alert.viewing(state) {
                continue;
            }
            if mac {
                state.setup.await_result(async move {
                    let mut permission = notification_permission().await;
                    if permission == NotificationPermission::Default {
                        permission = request_notification_permission().await;
                    }
                    if permission == NotificationPermission::Granted
                        && state
                            .alerts
                            .with_untracked(|all| all.get(&id) == Some(&alert))
                        && !alert.viewing(state)
                    {
                        show_notification(alert.notification(&id)).await;
                    }
                });
            } else if settings().frontend.is_mobile() && state.foreground.get_untracked() {
                banner.set(Some(id));
            }
            #[cfg(all(feature = "tui", not(target_os = "ios")))]
            if settings().frontend.is_tui() {
                crate::tui::bell();
            }
        }
    });
    if settings().frontend.is_mobile() {
        effect(move || {
            if banner.get().is_none() {
                return;
            }
            if !state.foreground.get() || state.setup.editing_ssh.get() {
                banner.set(None);
            } else {
                set_timeout(Duration::from_secs(5), move || banner.set(None));
            }
        });
    }
    banner
}

pub(super) fn banner(state: WindowState, id: Signal<Option<String>>) -> impl IntoElement {
    dynamic(move || {
        let Some((key, alert)) = id.get().and_then(|id| {
            state
                .alerts
                .with(|all| all.get(&id).cloned().map(|a| (id, a)))
        }) else {
            return view().absolute().into_element();
        };
        view()
            .flex_1()
            .min_w(px(0.0))
            .mr(px(8.0))
            .h(px(44.0))
            .role(AccessibilityRole::Button)
            .label(format!("{} · {}", alert.message, alert.source))
            .on_press(move || {
                open(state, &key);
                id.set(None);
            })
            .justify_center()
            .px(px(10.0))
            .rounded(px(10.0))
            .bg(colors::SELECTED)
            .child(
                text(alert.message)
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(alert.activity.color())
                    .truncate(),
            )
            .child(
                text(alert.source)
                    .text_size(px(12.0))
                    .text_color(colors::SECONDARY)
                    .truncate(),
            )
            .into_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn alert(t: &Terminal) -> Option<(String, Alert)> {
        let ssh = "developer@build.example";
        Alert::from_terminal(&Host::Ssh(ssh.into()), ssh, "core", t)
    }

    #[test]
    fn notifications_disclose_only_host_terminal_and_action() {
        let mut data = json!({"address":"t3","pid":31,"state":"live","created_ms":2,
            "title":"private prompt","cwd":"/private","argv":["sensitive command"],
            "status":{"state":"blocked","kind":"permission","msg":"private output"}});
        let (id, a) = alert(&serde_json::from_value(data.clone()).unwrap()).unwrap();
        let request = a.notification(&id);
        assert_eq!(request.title, "build.example · t3");
        assert_eq!(request.body, "Approval requested");
        assert_eq!(request.sound_path(), Some("Needs-Input.wav"));
        data["name"] = json!("build");
        data["status"]["state"] = json!("done");
        let (done, a) = alert(&serde_json::from_value(data.clone()).unwrap()).unwrap();
        let request = a.notification(&done);
        assert_eq!(request.title, "build.example · build");
        assert_eq!(request.sound_path(), Some("Complete.wav"));
        assert_ne!(id, done);
        data["pid"] = json!(42);
        assert_ne!(
            done,
            alert(&serde_json::from_value(data).unwrap()).unwrap().0
        );
    }

    #[test]
    fn idle_seen_completions_and_unavailable_terminals_stay_quiet() {
        let mut data = json!({"address":"t1","pid":3,"state":"live","created_ms":12,
            "turn":2,"labels":{"herdr.seen":"1"}});
        for state in ["idle", "working", "unknown", "done", "error", "blocked"] {
            data["status"] = json!({"state":state});
            assert_eq!(
                alert(&serde_json::from_value(data.clone()).unwrap()).is_some(),
                matches!(state, "done" | "blocked" | "error")
            );
        }
        data["status"] = json!({"state":"done"});
        data["labels"]["herdr.seen"] = json!("2");
        assert!(alert(&serde_json::from_value(data.clone()).unwrap()).is_none());
        data["status"] = json!({"state":"error"});
        data["pid"] = json!(null);
        assert!(alert(&serde_json::from_value(data).unwrap()).is_none());
    }
}
