fn main() {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("../../target"));
    let kit = target
        .join("ghostty/GhosttyKit.xcframework/macos-arm64_x86_64")
        .canonicalize()
        .expect("Run scripts/ghostty first");
    let archive = kit.join("libroamghostty.a");
    println!("cargo:rerun-if-changed={}", archive.display());
    println!("cargo:rerun-if-changed=src/terminal.m");
    println!("cargo:rerun-if-changed=src/terminal_settings.m");
    for framework in [
        "QuartzCore",
        "UniformTypeIdentifiers",
        "UserNotifications",
        "CoreText",
        "CoreGraphics",
        "CoreVideo",
        "Carbon",
        "IOSurface",
        "CoreServices",
        "IOKit",
        "CoreImage",
        "ImageIO",
        "AVFoundation",
        "AudioToolbox",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rustc-link-lib=c++");
    println!("cargo:rustc-link-lib=z");
    println!("cargo:rustc-link-search=native={}", kit.display());
    println!("cargo:rustc-link-lib=static=roamghostty");
    for file in [
        "agent",
        "agent_history",
        "agent_composer",
        "agent_approval",
        "agent_timeline",
        "agent_rich",
        "agent_media",
    ] {
        println!("cargo:rerun-if-changed=src/{file}.m");
    }
    println!("cargo:rerun-if-changed=src/surfaces.m");
    println!("cargo:rustc-link-lib=framework=MetalKit");
    println!("cargo:rustc-link-lib=framework=Metal");
    println!("cargo:rerun-if-changed=src/macos.m");
    println!("cargo:rerun-if-changed=src/pane_wheel.m");
    println!("cargo:rerun-if-changed=src/interface_font.m");
    println!("cargo:rerun-if-changed=src/landscape.m");
    println!("cargo:rerun-if-changed=src/settings.m");
    println!("cargo:rerun-if-changed=src/chrome_profiles.m");
    println!("cargo:rerun-if-changed=src/browser_menus.m");
    println!("cargo:rerun-if-changed=src/toolbar.m");
    println!("cargo:rerun-if-changed=src/tab_usage.m");
    println!("cargo:rerun-if-changed=src/extension_toolbar.m");
    println!("cargo:rerun-if-changed=src/find.m");
    println!("cargo:rerun-if-changed=src/downloads.m");
    println!("cargo:rerun-if-changed=src/permissions.m");
    println!("cargo:rerun-if-changed=src/web_notifications.m");
    println!("cargo:rerun-if-changed=src/shield.m");
    println!("cargo:rerun-if-changed=src/git.m");
    println!("cargo:rerun-if-changed=src/topics.swift");
    let object = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("topics.o");
    let sdk = std::process::Command::new("xcrun")
        .arg("--show-sdk-path")
        .output()
        .unwrap();
    let sdk = std::str::from_utf8(&sdk.stdout).unwrap().trim();
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    assert!(
        std::process::Command::new("swiftc")
            .args([
                "-parse-as-library",
                "-O",
                "-emit-object",
                "-target",
                "arm64-apple-macosx26.0",
                "src/topics.swift",
                "-o"
            ])
            .arg(&object)
            .status()
            .unwrap()
            .success()
    );
    cc::Build::new()
        .object(object)
        .include(kit.join("Headers"))
        .file("src/macos.m")
        .flag("-fobjc-arc")
        .compile("roam_host");
}
