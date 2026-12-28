fn main() {
    println!("cargo:rerun-if-changed=src/surfaces.m");
    println!("cargo:rustc-link-lib=framework=MetalKit");
    println!("cargo:rustc-link-lib=framework=Metal");
    println!("cargo:rerun-if-changed=src/macos.m");
    println!("cargo:rerun-if-changed=src/settings.m");
    println!("cargo:rerun-if-changed=src/chrome_profiles.m");
    println!("cargo:rerun-if-changed=src/toolbar.m");
    println!("cargo:rerun-if-changed=src/downloads.m");
    println!("cargo:rerun-if-changed=src/permissions.m");
    println!("cargo:rerun-if-changed=src/shield.m");
    println!("cargo:rerun-if-changed=src/git.m");
    cc::Build::new()
        .file("src/macos.m")
        .flag("-fobjc-arc")
        .compile("ply_host");
}
