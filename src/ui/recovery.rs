//! Reconnect an existing selection only. Never replay a launch, upload or input.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Retry {
    attempts: u8,
    at: Option<Instant>,
}

impl Retry {
    pub(super) fn at_pending(self) -> bool {
        self.at.is_some()
    }

    pub(super) fn active(self) -> bool {
        self.attempts > 0
    }

    pub(super) fn schedule(&mut self, error: &str) -> bool {
        if self.at.is_some() {
            return true;
        }
        let reason = error.to_ascii_lowercase();
        if [
            "host key",
            "host identification",
            "permission denied",
            "authentication",
            "not trusted",
            "incompatible",
            "does not support",
            "select it again",
            "select the terminal again",
            "read-only",
            "observer",
            "not found",
            "no such terminal",
        ]
        .iter()
        .any(|s| reason.contains(s))
        {
            return false;
        }
        let Some(&ms) = [250, 500, 1000, 2000, 4000, 8000, 15000].get(self.attempts as usize)
        else {
            return false;
        };
        self.attempts += 1;
        self.at = Some(Instant::now() + Duration::from_millis(ms));
        true
    }

    pub(super) fn ready(&mut self) -> bool {
        if self.at.is_some_and(|at| Instant::now() >= at) {
            self.at = None;
            return true;
        }
        false
    }
}

impl WindowState {
    pub(super) fn recover(self, error: &str) {
        let Some(target) = self.selected.get_untracked() else {
            return;
        };
        if !target.identity.known() || !self.recovery.with(|r| r.schedule(error)) {
            self.detach(error);
            return;
        }
        // Invalidate queued callbacks before a replacement widget can open.
        self.generation.update(|n| *n = n.wrapping_add(1));
        self.viewer.replace(None);
        self.terminal_grid.replace(None);
        self.attached.set(false);
        self.find.reset();
        self.terminal_focused.set(false);
        self.terminal_pressed.replace(false);
        self.notice.set("Reconnecting…".into());
    }

    // After a cold start, only peek. A saved selection must never resize a
    // terminal on another device or mark a turn seen just because the app opened.
    pub(super) fn restore_initial(self) -> bool {
        let Some(target) = self.initial_target.get() else {
            return false;
        };
        if self.generation.get_untracked() != 0
            || self.launching.get_untracked()
            || self.setup.editing_ssh.get_untracked()
            || self.setup.active.get_untracked() != target.host
        {
            self.initial_target.replace(None);
            return false;
        }
        let Some(machine) = self.setup.machine(&target.host) else {
            self.initial_target.replace(None);
            return false;
        };
        if self.viewport.get_untracked().is_none()
            || machine
                .listing
                .with_untracked(|l| !l.connected && l.notice.is_none())
        {
            return false;
        }
        self.initial_target.replace(None);
        if self.available(&target) && self.can_observe(&target.host) {
            self.start_attachment(target, AttachMode::Observe, true);
            return true;
        }
        false
    }

    pub(super) fn restore(self) -> bool {
        if !self.recovery.get().active()
            || self.viewer.with(|v| v.is_some())
            || self.setup.editing_ssh.get_untracked()
            || self.viewport.get_untracked().is_none()
        {
            return false;
        }
        let Some(target) = self.selected.get_untracked() else {
            return false;
        };
        let Some(machine) = self.setup.machine(&target.host) else {
            self.detach("Machine unavailable");
            return true;
        };
        if !machine.listing.with_untracked(|l| l.connected) || !self.recovery.with(Retry::ready) {
            return false;
        }
        if !self.available(&target) {
            self.detach("The terminal ended or changed. Select a terminal to continue.");
            return true;
        }
        let mode = if self.observing.get_untracked() {
            AttachMode::Observe
        } else {
            AttachMode::Resume
        };
        self.start_attachment(target, mode, true);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_are_bounded_and_skip_auth_and_identity_errors() {
        for error in [
            "SSH: Permission denied",
            "Host key verification failed",
            "Terminal changed. Select it again.",
        ] {
            assert!(!Retry::default().schedule(error));
        }
        let mut r = Retry::default();
        for _ in 0..7 {
            assert!(r.schedule("connection reset"));
            assert!(!r.ready());
            r.at = Some(Instant::now());
            assert!(r.ready());
            assert!(!r.ready());
        }
        assert!(!r.schedule("connection reset"));
    }
}
