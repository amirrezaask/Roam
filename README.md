# Ply

Ply is a keyboard-first browser for Apple Silicon Macs running macOS 26 or later. Each tab owns a horizontally scrolling canvas of columns with vertically stacked panes.

## Design

- [Product specification](docs/browser-spec.md)
- [Technical architecture](docs/architecture.md)
- [Implementation plan and acceptance checks](docs/implementation-plan.md)
- [Interactive HTML study](docs/canvas.html) — open locally with `open docs/canvas.html`. The prototype uses offline sample pages.

## Run the scaffold

With Rust and Cargo installed, run `cargo run --locked` from the repository root. The executable prints an initialization message and exits. Check its version with `cargo run --locked -- --version`.

The workspace starts with the application in `crates/app`. The next milestone, M0, will validate Rune and Chromium embedding through CEF in `crates/browser-engine`. No browser runtime is bundled yet.

## License

[MIT](LICENSE)
