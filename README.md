# Ply

Ply is a keyboard-first browser for Apple Silicon Macs running macOS 26 or later. The current development build opens one Chromium pane. In the planned layout, each tab owns a horizontally scrolling canvas of columns with vertically stacked panes.

## Design

- [Product specification](docs/browser-spec.md)
- [Technical architecture](docs/architecture.md)
- [Implementation plan and acceptance checks](docs/implementation-plan.md)
- [Interactive HTML study](docs/canvas.html) — open locally with `open docs/canvas.html`. The prototype uses offline sample pages.

## Run the browser

Use an Apple Silicon Mac with macOS 26+, Rust, Xcode command line tools and CMake. The first build fetches the pinned Rune revision and the CEF SDK. Run from the repository root.

```sh
scripts/ply
scripts/ply https://example.com
scripts/check-m1              # Local redirect and scroll check, requires Python 3
```

Press ⌘L to enter a web address or Google search. Return opens it and Escape cancels editing. Use ⌘[ and ⌘] for history, ⌘R to reload and ⌥⌘I for Chromium DevTools. After building, launch again with `open target/debug/Ply.app`.

**Use test data only.** Sessions are temporary and use Chromium’s mock Keychain to avoid password prompts. Avoid signing in or entering real secrets. Ply leaves macOS Keychain settings alone.

See [M1 navigation and scrolling](docs/m1.md) for measurements and limitations.

## Run the M0 probe

```sh
scripts/m0                    # Build and launch the Rune-composited probe
PLY_VIEW=native scripts/m0    # Compare native CEF child views
scripts/check-m0              # Four automated launches, requires Python 3
```

The test window has two local, animated Chromium documents and a Rune waveform. Try Pair, Overview, Slide, Zoom and Palette. Click an input to try text entry. The palette is a visual overlap test. Close the window to end the run.

See [M0 measurements](docs/m0.md) for the rendering comparison.

## License

[MIT](LICENSE)
