use std::process::Command;

#[test]
fn version_matches_workspace() -> std::io::Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_roam"))
        .arg("--version")
        .output()?;
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        concat!("Roam ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    Ok(())
}
