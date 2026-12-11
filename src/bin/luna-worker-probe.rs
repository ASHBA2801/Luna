#[cfg(windows)]
#[path = "../spike/worker.rs"]
mod worker;

#[cfg(windows)]
fn main() -> luna_phase_zero::Result<()> {
    worker::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The worker probe requires Windows.");
}
