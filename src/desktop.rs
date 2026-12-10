use std::process::ExitCode;

#[cfg(target_os = "linux")]
use nsh_platform_linux::{AppOptions, AppSource, Root, run_app};
#[cfg(target_os = "macos")]
use nsh_platform_macos::{AppOptions, AppSource, Root, run_app};

pub fn run() -> ExitCode {
    let result = run_app(
        AppSource::Rust(Root::of::<crate::ui::App>()),
        AppOptions {
            app_id: "org.minifish.herdrlet".into(),
            title: crate::APP_NAME.into(),
            #[cfg(all(target_os = "macos", debug_assertions))]
            icon: {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("assets/herdrlet-icon.icns");
                path.is_file().then_some(path)
            },
            size: (920, 620),
            ..Default::default()
        },
    );
    #[cfg(target_os = "linux")]
    let result = result.into();
    result
}
