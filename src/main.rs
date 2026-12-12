mod core;
#[cfg(all(feature = "desktop", not(target_os = "ios")))]
mod desktop;
mod hosts;
#[cfg(all(feature = "mobile", target_os = "ios"))]
mod mobile;
#[cfg(all(feature = "tui", not(target_os = "ios")))]
mod tui;
mod ui;
mod wire;

#[cfg(not(target_os = "ios"))]
use std::{ffi::OsString, path::Path, process::ExitCode};

#[cfg(not(target_os = "ios"))]
use wire::Endpoint;

const APP_NAME: &str = "Herdrlet";

#[cfg(all(not(target_os = "ios"), not(any(feature = "desktop", feature = "tui"))))]
compile_error!("Enable the desktop or tui feature to build herdrlet.");
#[cfg(all(target_os = "ios", not(feature = "mobile")))]
compile_error!("Enable the mobile feature to build herdrlet for iOS.");

#[derive(Clone, Copy)]
enum Frontend {
    #[cfg(all(feature = "desktop", not(target_os = "ios")))]
    Desktop,
    #[cfg(all(feature = "tui", not(target_os = "ios")))]
    Tui,
    #[cfg(target_os = "ios")]
    Mobile,
}

impl Frontend {
    fn is_tui(self) -> bool {
        match self {
            #[cfg(all(feature = "desktop", not(target_os = "ios")))]
            Self::Desktop => false,
            #[cfg(all(feature = "tui", not(target_os = "ios")))]
            Self::Tui => true,
            #[cfg(target_os = "ios")]
            Self::Mobile => false,
        }
    }

    fn is_mobile(self) -> bool {
        cfg!(target_os = "ios")
    }

    #[cfg(not(target_os = "ios"))]
    fn run(self) -> ExitCode {
        match self {
            #[cfg(feature = "desktop")]
            Self::Desktop => desktop::run(),
            #[cfg(feature = "tui")]
            Self::Tui => match tui::run() {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            },
        }
    }
}

fn connection_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("start Herdr connection worker")
}

#[cfg(all(feature = "mobile", target_os = "ios"))]
fn main() {
    let runtime = connection_runtime();
    ui::configure(runtime.handle().clone(), None, Frontend::Mobile);
    mobile::run();
}

#[cfg(not(target_os = "ios"))]
fn main() -> ExitCode {
    let mut args = std::env::args_os();
    let executable = args.next().unwrap_or_else(|| env!("CARGO_BIN_NAME").into());
    let name = Path::new(&executable)
        .file_name()
        .unwrap_or(&executable)
        .to_string_lossy();
    let args: Vec<_> = args.collect();
    let (frontend, args) = match args.as_slice() {
        #[cfg(feature = "tui")]
        [flag, rest @ ..] if flag == "--tui" => (Frontend::Tui, rest),
        #[cfg(feature = "desktop")]
        args => (Frontend::Desktop, args),
        #[cfg(not(feature = "desktop"))]
        args => (Frontend::Tui, args),
    };
    if matches!(args, [flag] if flag == "--help" || flag == "-h") {
        println!("{}", usage(&name));
        return ExitCode::SUCCESS;
    }
    let endpoint = match endpoint(args) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            eprintln!("{error}\n{}", usage(&name));
            return ExitCode::FAILURE;
        }
    };
    let runtime = connection_runtime();
    ui::configure(runtime.handle().clone(), endpoint, frontend);
    let result = frontend.run();
    runtime.shutdown_timeout(std::time::Duration::from_millis(300));
    result
}

#[cfg(not(target_os = "ios"))]
fn endpoint(args: &[OsString]) -> Result<Option<Endpoint>, String> {
    let endpoint = match args {
        [] => return Ok(None),
        [flag, path] if flag == "--socket" && !path.is_empty() => Endpoint::Local(path.into()),
        [flag, host] if flag == "--ssh" => {
            let host = host.to_str().ok_or("Invalid SSH host")?;
            Endpoint::Ssh(host.into())
        }
        _ => return Err("Invalid arguments".into()),
    };
    Ok(Some(endpoint))
}

#[cfg(not(target_os = "ios"))]
fn usage(name: &str) -> String {
    let tui = if cfg!(feature = "tui") {
        " [--tui]"
    } else {
        ""
    };
    format!("Usage: {name}{tui} [--socket PATH | --ssh [USER@]HOST]")
}
