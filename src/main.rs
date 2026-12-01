#![deny(unsafe_op_in_unsafe_fn)]

mod model;
mod shortcuts;
mod theme;
#[cfg(windows)]
mod windows;

fn main() {
    #[cfg(windows)]
    if let Err(error) = windows::run() {
        eprintln!("Organazio: {error}");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    eprintln!("Organazio only manages windows on Windows.");
}
