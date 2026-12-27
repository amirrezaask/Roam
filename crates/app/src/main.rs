fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("Ply {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    println!("Ply · workspace initialized");
}
