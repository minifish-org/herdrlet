use std::process::ExitCode;

#[cfg(target_os = "linux")]
use nsh_platform_linux::{AppOptions, AppSource, Root, run_app};
#[cfg(target_os = "macos")]
use nsh_platform_macos::{AppOptions, AppSource, Root, run_app};

pub fn run() -> ExitCode {
    let result = run_app(
        AppSource::Rust(Root::of::<crate::ui::App>()),
        AppOptions {
            #[cfg(target_os = "linux")]
            app_id: "org.hcview.Client".into(),
            title: "hcview".into(),
            size: (920, 620),
            ..Default::default()
        },
    );
    #[cfg(target_os = "linux")]
    let result = result.into();
    result
}
