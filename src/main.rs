#![deny(unsafe_op_in_unsafe_fn)]

mod backdrop;
mod distribution;
mod model;
mod setup;
mod shadow;
mod shortcuts;
mod theme;
mod update;
#[cfg(windows)]
mod windows;

fn main() {
    #[cfg(all(windows, feature = "setup"))]
    if std::env::args().any(|a| a == "--setup-preview") {
        if let Err(error) = windows::setup_ui(true) {
            windows::distribution_message(&error, false);
            std::process::exit(1);
        }
        return;
    }
    #[cfg(windows)]
    if let Err(error) = if std::env::args().any(|a| a == "--prepare-install") {
        std::env::args_os()
            .nth(2)
            .ok_or_else(|| "Missing installation folder".to_string())
            .and_then(|path| windows::prepare_install(std::path::Path::new(&path)))
    } else {
        windows::run()
    } {
        eprintln!("Organazio: {error}");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    eprintln!("Organazio only manages windows on Windows.");
}
