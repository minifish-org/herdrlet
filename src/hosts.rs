use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Host {
    Local,
    Ssh(String),
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Hosts {
    pub ssh: Vec<String>,
    pub last: Option<Host>,
}

impl Hosts {
    pub fn load() -> io::Result<Self> {
        Self::read(&config_path()?)
    }

    pub fn remember(&mut self, host: Host) -> io::Result<()> {
        self.save_success(&config_path()?, host, true)
    }

    pub fn learn(&mut self, address: String) -> io::Result<()> {
        if self.ssh.contains(&address) {
            return Ok(());
        }
        self.save_success(&config_path()?, Host::Ssh(address), false)
    }

    pub fn forget(&mut self, address: &str) -> io::Result<()> {
        self.update(&config_path()?, |saved| saved.remove(address))
    }

    fn read(path: &Path) -> io::Result<Self> {
        match File::open(path) {
            Ok(file) => serde_json::from_reader(io::BufReader::new(file)).map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn save_success(&mut self, path: &Path, host: Host, select: bool) -> io::Result<()> {
        self.update(path, |saved| saved.record(host, select))
    }

    fn update(&mut self, path: &Path, change: impl FnOnce(&mut Self) -> bool) -> io::Result<()> {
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
        let (mut saved, repair) = match Self::read(path) {
            Ok(saved) => (saved, false),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
                ) =>
            {
                (self.clone(), true)
            }
            Err(error) => return Err(error),
        };
        if change(&mut saved) || repair {
            saved.write(path, folder)?;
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
            changed = true;
        }
        changed
    }

    fn remove(&mut self, address: &str) -> bool {
        let count = self.ssh.len();
        self.ssh.retain(|alias| alias != address);
        if matches!(&self.last, Some(Host::Ssh(alias)) if alias == address) {
            self.last = None;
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

fn config_path() -> io::Result<PathBuf> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".config")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "could not find settings folder"))?;
    Ok(config.join("hcview/hosts.json"))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn remembers_successful_hosts_and_merges_updates() -> io::Result<()> {
        let folder = env::temp_dir().join(format!("hcview-hosts-test-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&folder)?;
        let result = (|| {
            let path = folder.join("hcview/hosts.json");
            let mut first = Hosts::read(&path)?;
            assert_eq!(first, Hosts::default());
            let mut second = first.clone();
            first.save_success(&path, Host::Ssh("studio".into()), true)?;
            second.save_success(&path, Host::Ssh("user@server".into()), false)?;
            assert_eq!(second.last, Some(Host::Ssh("studio".into())));
            first.save_success(&path, Host::Ssh("studio".into()), true)?;
            assert_eq!(first.ssh, ["studio", "user@server"]);
            assert_eq!(first.last, Some(Host::Ssh("studio".into())));
            first.save_success(&path, Host::Local, true)?;
            assert_eq!(first.last, Some(Host::Local));
            assert_eq!(Hosts::read(&path)?, first);
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);

            fs::write(&path, b"{")?;
            assert!(Hosts::read(&path).is_err());
            first.save_success(&path, Host::Local, true)?;
            assert_eq!(Hosts::read(&path)?, first);

            first.save_success(&path, Host::Ssh("studio".into()), true)?;
            second.update(&path, |saved| saved.remove("studio"))?;
            assert_eq!(second.ssh, ["user@server"]);
            assert_eq!(second.last, None);
            assert_eq!(Hosts::read(&path)?, second);

            first.save_success(&path, Host::Local, true)?;
            first.update(&path, |saved| saved.remove("user@server"))?;
            assert_eq!(first.ssh, Vec::<String>::new());
            assert_eq!(first.last, Some(Host::Local));
            assert_eq!(Hosts::read(&path)?, first);
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(folder);
        result.and(cleanup)
    }
}
