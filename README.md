# Ply

Ply is a keyboard-first browser for Apple Silicon Macs running macOS 26 or later. Each tab owns a horizontally scrolling canvas of columns with vertically stacked panes.

## Design

- [Product specification](docs/browser-spec.md)
- [Technical architecture](docs/architecture.md)
- [Implementation plan and acceptance checks](docs/implementation-plan.md)
- [Interactive HTML study](docs/canvas.html) — open locally with `open docs/canvas.html`. The prototype uses offline sample pages.

## Run the M0 probe

Use an Apple Silicon Mac with macOS 26+, Rust, Xcode command line tools and CMake. The first build fetches the pinned Rune revision and the CEF SDK. Run from the repository root.

```sh
scripts/m0                    # Build and launch the Rune-composited probe
PLY_VIEW=native scripts/m0    # Compare native CEF child views
scripts/check-m0              # Four automated launches, requires Python 3
```

The test window has two local, animated Chromium documents and a Rune waveform. Try Pair, Overview, Slide, Zoom and Palette. Click an input to try text entry. The palette is a visual overlap test. Close the window to end the run.

This development bundle uses disposable profiles and Chromium’s mock Keychain. Use test input only. Never sign in or enter real secrets. The app does not change macOS Keychain settings.

Read the [M0 decision and measurements](docs/m0.md) before extending this into a browser.

## License

[MIT](LICENSE)
