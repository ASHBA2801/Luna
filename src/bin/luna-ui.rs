#[cfg(windows)]
fn main() -> luna_phase_zero::Result<()> {
    luna_phase_zero::fixture_ui::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Luna fixture browser requires Windows.");
    std::process::exit(1);
}
