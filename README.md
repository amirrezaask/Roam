# Roam

Roam is a keyboard-first browser for Apple Silicon Macs. **Each tab is a workspace** where you can arrange Chromium pages, Ghostty terminals and Codex conversations side by side.

Keep a local preview open while you run tests below it and discuss a failure with Codex in the next column. Switch tabs to work on something else. When you come back, the preview, shell and conversation are still together.

[Full-quality demo (30-second MP4)](docs/demo.mp4) · [Run Roam](#run-roam) · [Developer guide](docs/development.md)

[![Roam demo showing split browser panes, Codex, a terminal and both tab layouts](docs/demo.gif)](docs/demo.mp4)

[View a still screenshot](docs/screenshots/workspace.png)

## Try it in one tab

1. Open a long page and press **⌥⌘D** to open the same URL beside it. Scroll the second pane while keeping your place in the first.
2. Press **⇧⌘Return** to give the focused pane the whole tab. Press it again to restore the layout.
3. Press **⌃⌘A** to open an Agent beside the page. Choose a working folder in the composer before sending your first message. Roam uses your [local Codex installation](docs/m11.md#connect-codex).

To choose what goes where, press **⌘D** to split right or **⇧⌘D** to stack a pane below. Click Browser, Terminal or Agent in the dial. Drag a divider to resize the panes.

![Roam’s split chooser with Browser, Terminal and Agent options to the right of a web page](docs/screenshots/split.png)

## Everyday shortcuts

| Action | Shortcut |
| --- | --- |
| Open a tab or edit the current address | ⌘T or ⌘L |
| Focus a neighboring pane | ⌥⌘ + arrow key |
| Open a terminal alongside the focused pane | ⌃⌘T |
| Open Chromium DevTools beside the page | ⌥⌘I |
| Show the sidebar or list horizontal tabs | ⌘S |
| Open the command palette | ⇧⌘P |
| Open settings and keyboard shortcuts | ⌘, |

Choose vertical or horizontal tabs in **Settings → Appearance**. Both layouts hide the tab bar when only one tab is open. See [browser controls](docs/development.md#browser-controls) for bookmarks, history, private windows and site permissions.

## Run Roam

You'll need an Apple Silicon Mac running macOS 26 or later, Rust, Xcode Command Line Tools and CMake. From the repository root, run

```sh
scripts/roam
```

The first build fetches Rune, the Chromium Embedded Framework SDK and GhosttyKit. To open a specific page, run `scripts/roam https://rust-lang.org`.

**Use test data only while Roam is in development.** Regular windows keep local history, bookmarks and download records. New profiles keep website logins and include [Bitwarden](docs/extensions.md). Sign in and unlock your vault to save passwords. Existing profiles keep their storage settings. Change website storage in **Settings → Startup** and restart Roam.

## Explore the project

- [Product specification](docs/browser-spec.md) and [interactive layout prototype](docs/canvas.html) — open the prototype locally with `open docs/canvas.html`.
- [Technical architecture](docs/architecture.md) and [implementation plan](docs/implementation-plan.md)
- [Builds, test scripts and packaging](docs/development.md) · [Release checklist](docs/m8.md)

## License

[MIT](LICENSE)
