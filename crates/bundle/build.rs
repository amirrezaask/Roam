use std::{env, path::Path, process::Command};

fn main() {
    let out = env::var_os("OUT_DIR").unwrap();
    if env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }
    // Cargo nightlies use different directory depths below release/build.
    let Some(profile) = Path::new(&out).ancestors().find(|p| p.ends_with("release")) else {
        return;
    };
    for input in [
        "assets",
        "scripts",
        "Cargo.lock",
        "docs/upgrade.md",
        "LICENSE",
    ] {
        println!("cargo::rerun-if-changed=../../{input}");
    }
    println!("cargo::rerun-if-env-changed=CEF_PATH");
    println!(
        "cargo::rerun-if-changed={}/Roam.app/Contents/MacOS/Roam",
        profile.display()
    );
    let status = Command::new("scripts/package")
        .current_dir("../..")
        .arg("--from-cargo")
        .arg(profile)
        .arg(env::var_os("CARGO_BIN_FILE_ROAM_roam").unwrap())
        .arg(env::var_os("CARGO_BIN_FILE_BROWSER_ENGINE_roam-helper").unwrap())
        .status()
        .expect("run scripts/package");
    assert!(status.success(), "Roam.app packaging failed");
}
