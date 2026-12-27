fn main() {
    println!("cargo:rerun-if-changed=src/macos.m");
    println!("cargo:rerun-if-changed=src/settings.m");
    println!("cargo:rerun-if-changed=src/downloads.m");
    cc::Build::new()
        .file("src/macos.m")
        .flag("-fobjc-arc")
        .compile("ply_host");
}
