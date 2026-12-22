use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use nsh_core::platform::Appearance;
use serde::{Deserialize, Serialize};

const CURRENT_CONFIG: &str = "herdrlet/hosts.json";
const LEGACY_CONFIG: &str = "hcview/hosts.json";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Host {
    Local,
    Ssh(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TerminalTarget {
    pub host: Host,
    pub identity: crate::core::Identity,
    pub address: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct DesktopPreferences {
    pub sidebar_width: Option<u16>,
    pub sidebar_hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    pub font_size: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_font_size: Option<u8>,
    pub option_as_alt: [bool; 2],
}

impl DesktopPreferences {
    pub const DEFAULT_FONT_SIZE: u8 = 14;
    pub const MIN_FONT_SIZE: u8 = 8;
    pub const MAX_FONT_SIZE: u8 = 32;

    pub fn terminal_font_size(&self) -> u8 {
        // Older versions saved 13 even when only the sidebar changed.
        // Remember the default at save time so a later custom 13 survives.
        self.font_size
            .filter(|&size| {
                self.font_family.is_some() || size != self.default_font_size.unwrap_or(13)
            })
            .unwrap_or(Self::DEFAULT_FONT_SIZE)
            .clamp(Self::MIN_FONT_SIZE, Self::MAX_FONT_SIZE)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Appearance", rename_all = "lowercase")]
enum AppearanceSetting {
    Light,
    Dark,
    #[serde(other)]
    System,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Hosts {
    #[serde(with = "AppearanceSetting")]
    pub appearance: Appearance,
    pub ssh: Vec<String>,
    pub last: Option<Host>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop: Option<DesktopPreferences>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalTarget>,
}

impl Hosts {
    pub fn load() -> io::Result<Self> {
        Self::read(&config_root()?).map(|(saved, _)| saved)
    }

    pub fn remember(&mut self, host: Host) -> io::Result<()> {
        self.save_success(&config_root()?, host, true)
    }

    pub fn save_appearance(&mut self, value: Appearance) -> io::Result<()> {
        self.update(&config_root()?, |saved| {
            std::mem::replace(&mut saved.appearance, value) != value
        })
    }

    pub fn save_desktop(&mut self, value: DesktopPreferences) -> io::Result<()> {
        self.update(&config_root()?, |saved| {
            if saved.desktop.as_ref() == Some(&value) {
                return false;
            }
            saved.desktop = Some(value);
            true
        })
    }

    pub fn save_terminal(&mut self, target: &TerminalTarget) -> io::Result<()> {
        self.update(&config_root()?, |saved| saved.record_terminal(target))
    }

    fn record_terminal(&mut self, target: &TerminalTarget) -> bool {
        if !target.identity.known()
            || self.last.as_ref() != Some(&target.host)
            || self.terminal.as_ref() == Some(target)
        {
            return false;
        }
        self.terminal = Some(target.clone());
        true
    }

    pub fn learn(&mut self, address: String) -> io::Result<()> {
        if self.ssh.contains(&address) {
            return Ok(());
        }
        self.save_success(&config_root()?, Host::Ssh(address), false)
    }

    pub fn forget(&mut self, address: &str) -> io::Result<()> {
        self.update(&config_root()?, |saved| saved.remove(address))
    }

    // The flag records whether the next save should materialize the legacy settings.
    fn read(root: &Path) -> io::Result<(Self, bool)> {
        if let Some(saved) = Self::read_file(&root.join(CURRENT_CONFIG))? {
            return Ok((saved, false));
        }
        Ok(Self::read_file(&root.join(LEGACY_CONFIG))?
            .map_or_else(|| (Self::default(), false), |saved| (saved, true)))
    }

    fn read_file(path: &Path) -> io::Result<Option<Self>> {
        match File::open(path) {
            Ok(file) => serde_json::from_reader(io::BufReader::new(file))
                .map(Some)
                .map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn save_success(&mut self, root: &Path, host: Host, select: bool) -> io::Result<()> {
        self.update(root, |saved| saved.record(host, select))
    }

    fn update(&mut self, root: &Path, change: impl FnOnce(&mut Self) -> bool) -> io::Result<()> {
        let path = root.join(CURRENT_CONFIG);
        let folder = path.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "could not locate settings folder",
            )
        })?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path.with_extension("lock"))?;
        lock.lock()?;

        // Merge each edit with the latest settings, including changes from other windows.
        let (mut saved, rewrite) = match Self::read(root) {
            Ok(read) => read,
            Err(error) if invalid_config(&error) => (self.clone(), true),
            Err(error) => return Err(error),
        };
        if change(&mut saved) || rewrite {
            saved.write(&path, folder)?;
        }
        *self = saved;
        Ok(())
    }

    fn record(&mut self, host: Host, select: bool) -> bool {
        let mut changed = false;
        if let Host::Ssh(alias) = &host
            && !self.ssh.contains(alias)
        {
            self.ssh.push(alias.clone());
            changed = true;
        }
        if select && self.last.as_ref() != Some(&host) {
            self.last = Some(host);
            self.terminal = None;
            changed = true;
        }
        changed
    }

    fn remove(&mut self, address: &str) -> bool {
        let count = self.ssh.len();
        self.ssh.retain(|alias| alias != address);
        if matches!(&self.last, Some(Host::Ssh(alias)) if alias == address) {
            self.last = None;
            self.terminal = None;
            return true;
        }
        self.ssh.len() != count
    }

    fn write(&self, path: &Path, folder: &Path) -> io::Result<()> {
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let (temp, file) = loop {
            let suffix = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let temp = folder.join(format!(".hosts-{}-{suffix}.tmp", std::process::id()));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temp)
            {
                Ok(file) => break (temp, file),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        };
        let result = (|| {
            let mut file = file;
            serde_json::to_writer_pretty(&mut file, self)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
}

fn invalid_config(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
    )
}

#[cfg(not(target_os = "ios"))]
fn config_root() -> io::Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".config")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "could not find settings folder"))
}

#[cfg(target_os = "ios")]
fn config_root() -> io::Result<PathBuf> {
    env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join("Library/Application Support"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "could not find app storage"))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn terminal_font_tracks_the_default_and_preserves_custom_zoom() {
        for (settings, expected) in [
            (r#"{}"#, 14),
            (r#"{"font_size":13,"sidebar_width":256}"#, 14),
            (r#"{"font_size":16}"#, 16),
            (r#"{"font_size":13,"default_font_size":14}"#, 13),
            (r#"{"font_family":"Menlo","font_size":13}"#, 13),
            (r#"{"font_size":1}"#, 8),
            (r#"{"font_size":255}"#, 32),
        ] {
            let prefs: DesktopPreferences = serde_json::from_str(settings).unwrap();
            assert_eq!(prefs.terminal_font_size(), expected);
            let saved = serde_json::to_vec(&prefs).unwrap();
            let restored: DesktopPreferences = serde_json::from_slice(&saved).unwrap();
            assert_eq!(restored, prefs);
            assert_eq!(restored.terminal_font_size(), expected);
        }
    }

    #[test]
    fn remembers_successful_hosts_and_merges_updates() -> io::Result<()> {
        let folder = env::temp_dir().join(format!("herdrlet-hosts-test-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&folder)?;
        let result = (|| {
            let path = folder.join(CURRENT_CONFIG);
            let mut first = Hosts::read(&folder)?.0;
            assert_eq!(first, Hosts::default());
            let mut second = first.clone();
            first.save_success(&folder, Host::Ssh("studio".into()), true)?;
            second.save_success(&folder, Host::Ssh("user@server".into()), false)?;
            assert_eq!(second.last, Some(Host::Ssh("studio".into())));
            first.save_success(&folder, Host::Ssh("studio".into()), true)?;
            assert_eq!(first.ssh, ["studio", "user@server"]);
            assert_eq!(first.last, Some(Host::Ssh("studio".into())));
            first.save_success(&folder, Host::Local, true)?;
            assert_eq!(first.last, Some(Host::Local));
            assert_eq!(Hosts::read(&folder)?.0, first);
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);

            fs::write(&path, b"{")?;
            assert!(Hosts::read(&folder).is_err());
            first.save_success(&folder, Host::Local, true)?;
            assert_eq!(Hosts::read(&folder)?.0, first);

            first.save_success(&folder, Host::Ssh("studio".into()), true)?;
            second.update(&folder, |saved| saved.remove("studio"))?;
            assert_eq!(second.ssh, ["user@server"]);
            assert_eq!(second.last, None);
            assert_eq!(Hosts::read(&folder)?.0, second);

            first.save_success(&folder, Host::Local, true)?;
            first.update(&folder, |saved| saved.remove("user@server"))?;
            assert_eq!(first.ssh, Vec::<String>::new());
            assert_eq!(first.last, Some(Host::Local));
            assert_eq!(Hosts::read(&folder)?.0, first);
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(folder);
        result.and(cleanup)
    }

    #[test]
    fn migrates_legacy_host_selection_on_first_save() -> io::Result<()> {
        let folder = env::temp_dir().join(format!(
            "herdrlet-hosts-migration-test-{}",
            std::process::id()
        ));
        DirBuilder::new().mode(0o700).create(&folder)?;
        let result = (|| {
            let legacy = folder.join(LEGACY_CONFIG);
            let current = folder.join(CURRENT_CONFIG);
            let old_contents = br#"{"ssh":["studio"],"last":{"ssh":"studio"}}"#;
            fs::create_dir(legacy.parent().unwrap())?;
            fs::write(&legacy, old_contents)?;

            let loaded = Hosts::read(&folder)?.0;
            assert_eq!(loaded.ssh, ["studio"]);
            assert_eq!(loaded.last, Some(Host::Ssh("studio".into())));
            assert!(!current.exists());

            let mut stale = Hosts::default();
            stale.save_success(&folder, Host::Ssh("new-host".into()), false)?;
            assert!(current.is_file());
            assert_eq!(stale.ssh, ["studio", "new-host"]);
            assert_eq!(stale.last, loaded.last);

            stale.update(&folder, |saved| saved.remove("studio"))?;
            let saved = Hosts::read(&folder)?.0;
            assert_eq!(saved.ssh, ["new-host"]);
            assert_eq!(saved.last, None);
            assert_eq!(fs::read(legacy)?, old_contents);
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(folder);
        result.and(cleanup)
    }

    #[test]
    fn appearance_defaults_to_system_and_round_trips_with_existing_preferences() {
        for json in [r#"{}"#, r#"{"appearance":"unknown"}"#] {
            assert_eq!(
                serde_json::from_str::<Hosts>(json).unwrap().appearance,
                Appearance::System
            );
        }
        for (mode, name) in [
            (Appearance::System, "system"),
            (Appearance::Dark, "dark"),
            (Appearance::Light, "light"),
        ] {
            let saved = Hosts {
                appearance: mode,
                ssh: vec!["studio".into()],
                ..Default::default()
            };
            let value = serde_json::to_value(&saved).unwrap();
            assert_eq!(value["appearance"], name);
            assert_eq!(serde_json::from_value::<Hosts>(value).unwrap(), saved);
        }
    }

    #[test]
    fn last_terminal_is_scoped_to_the_successfully_selected_host() {
        let host = Host::Ssh("work".into());
        let target = TerminalTarget {
            host: host.clone(),
            address: "t1".into(),
            identity: crate::core::Identity {
                core_id: "one".into(),
                created_ms: 700,
                pid: Some(99),
            },
        };
        let mut saved: Hosts = serde_json::from_str(r#"{"last":"local","ssh":["work"]}"#).unwrap();
        assert!(!saved.record_terminal(&target));
        saved.record(host.clone(), true);
        assert!(saved.record_terminal(&target));
        assert!(!saved.record_terminal(&target));
        let mut other: Hosts =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(other.terminal.as_ref(), Some(&target));
        other.record(Host::Local, true);
        assert!(other.terminal.is_none());
        saved.remove("work");
        assert!(saved.terminal.is_none());
    }
}
