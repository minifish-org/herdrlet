use nsh_platform_ios::{AppOptions, AppSource, Root, run_app};

pub fn run() -> ! {
    run_app(
        AppSource::Rust(Root::of::<crate::ui::App>()),
        AppOptions::default(),
    )
}
