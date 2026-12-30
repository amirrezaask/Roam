fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("Roam {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if !std::env::current_exe()
        .unwrap()
        .ends_with("Roam.app/Contents/MacOS/Roam")
    {
        eprintln!("Run scripts/roam to bundle Roam with Chromium and its sandbox helpers.");
        return;
    }
    objc2::rc::autoreleasepool(|_| browser::run());
}
mod browser;
