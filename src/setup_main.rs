#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(dead_code)]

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
    #[cfg(windows)]
    if let Err(error) = windows::setup_ui(std::env::args().any(|a| a == "--preview")) {
        windows::distribution_message(&error, false);
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    eprintln!("Organazio Setup requires Windows.");
}
