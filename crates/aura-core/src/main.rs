#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    aura_core::local::serve()
}

#[cfg(not(unix))]
fn main() {
    eprintln!("The daemon transport currently requires Unix sockets.");
    std::process::exit(1);
}
