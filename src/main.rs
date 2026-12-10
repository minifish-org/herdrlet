mod core;
#[cfg(feature = "desktop")]
mod desktop;
mod hosts;
#[cfg(feature = "tui")]
mod tui;
mod ui;
mod wire;

use std::{ffi::OsString, path::Path, process::ExitCode};

use wire::Endpoint;

const APP_NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(not(any(feature = "desktop", feature = "tui")))]
compile_error!("Enable the desktop or tui feature to build herdrlet.");

#[derive(Clone, Copy)]
enum Frontend {
    #[cfg(feature = "desktop")]
    Desktop,
    #[cfg(feature = "tui")]
    Tui,
}

impl Frontend {
    fn is_tui(self) -> bool {
        match self {
            #[cfg(feature = "desktop")]
            Self::Desktop => false,
            #[cfg(feature = "tui")]
            Self::Tui => true,
        }
    }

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

fn main() -> ExitCode {
    let mut args = std::env::args_os();
    let executable = args.next().unwrap_or_else(|| APP_NAME.into());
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
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("start Herdr connection worker");
    ui::configure(runtime.handle().clone(), endpoint, frontend);
    let result = frontend.run();
    runtime.shutdown_timeout(std::time::Duration::from_millis(300));
    result
}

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

fn usage(name: &str) -> String {
    let tui = if cfg!(feature = "tui") {
        " [--tui]"
    } else {
        ""
    };
    format!("Usage: {name}{tui} [--socket PATH | --ssh [USER@]HOST]")
}
