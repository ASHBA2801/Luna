#[cfg(windows)]
#[path = "../spike/webview.rs"]
mod webview;

#[cfg(windows)]
fn main() -> luna_phase_zero::Result<()> {
    webview::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The WebView2 probe requires Windows.");
}
