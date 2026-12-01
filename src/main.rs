#![deny(unsafe_op_in_unsafe_fn)]

mod model;
#[cfg(windows)]
mod windows;

fn main() {
    #[cfg(windows)]
    if let Err(error) = windows::run() {
        eprintln!("GridWM: {error}");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    eprintln!("GridWM управляет окнами только на Windows.");
}
