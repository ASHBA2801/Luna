#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "../interactive_browser.rs"]
mod interactive_browser;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    if let Some(result) = std::env::args()
        .nth(1)
        .as_deref()
        .and_then(interactive_browser::run_setup_command)
    {
        return if result.is_ok() {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        };
    }
    match interactive_browser::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            interactive_browser::startup_error(&error.to_string());
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Luna Interactive Browser requires Windows.");
}
