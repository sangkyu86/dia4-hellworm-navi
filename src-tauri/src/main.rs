#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod native;

#[cfg(windows)]
fn main() {
    let check = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--check-windows");
    if let Err(e) = native::run(check) {
        if !check {
            native::error(&e.to_string());
        }
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This overlay requires Windows.");
}
