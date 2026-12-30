# Building and testing Roam

[Back to Roam](../README.md)

## Run the browser

Use an Apple Silicon Mac with macOS 26+, nightly Rust (for Cargo artifact dependencies), Python 3, Xcode command line tools and CMake. The first build fetches the pinned Rune revision, CEF SDK and GhosttyKit. Run `scripts/ghostty && scripts/cef-sdk` before using Cargo directly on a clean checkout. Run from the repository root.

```sh
scripts/roam
scripts/roam https://example.com
scripts/check-m1              # Local redirect and scroll check, requires Python 3
scripts/check-m2              # Four live panes, scrolling, state and layout checks
scripts/check-m3              # Sidebar, tabs, palette and real link clicks
scripts/check-m5              # Startup, local history and private isolation
scripts/check-extensions      # Local Chrome extension and manager
scripts/check-chromium-tabs   # Extension focus and form fill across splits
scripts/check-web-links       # macOS URL delivery and original tab survival
scripts/check-m6              # Filtering, cookies, site exceptions and startup traffic
scripts/check-m7              # Git commits, startup pull and data boundaries
scripts/check-m9              # Mixed native panes and Chromium
scripts/check-m10             # Embedded Ghostty, shell lifecycle and input
```

### Video playback

Development, release and DMG builds use [Anomaly’s CEF 158.0.7](https://github.com/anomalyco/cef-builds/releases/tag/158.0.7%2Bg8900448%2Bchromium-158.0.8127.108) for H.264 and AAC playback. After a clean, the build downloads the Apple Silicon SDK from GitHub and verifies its pinned SHA-256 before extraction. A failed download or checksum stops the build. To prepare an offline build, pass the matching archive to `scripts/cef-sdk --install-codecs ARCHIVE`.

```sh
scripts/roam --build-only
scripts/check-media           # Local H.264/AAC playback, requires FFmpeg with libx264 and AAC
ROAM_TEST_APP=/Volumes/Roam/Roam.app scripts/check-media  # With the DMG mounted
```

Set `CEF_PATH` to override the SDK explicitly. For Cargo with a custom target directory, use `CEF_PATH="$(scripts/cef-sdk)" cargo build` after preparing GhosttyKit. When updating CEF, keep the Cargo bindings, `.cargo/config.toml`, and the SDK version and checksum in `scripts/cef-sdk` in sync. Review the upstream release’s codec licensing notice before redistributing builds.

## Browser controls

Use ⌘T for a new tab with the address field focused. In Settings → Appearance choose vertical tabs (default) or horizontal tabs in a separate row below the toolbar. Both layouts hide the tab bar for a single tab, even with split panes. Opening a second tab restores the chosen layout. Both layouts show site favicons and distinct terminal and agent icons. ⌘S toggles the sidebar or lists all horizontal tabs. Right-click a tab to manage it. Right-click empty sidebar space for placement, hover reveal and Control-Tab previews. Related browser tabs group into topics automatically. Click a topic to collapse or expand it. Right-click it to ungroup or close its tabs. Settings → Appearance → Organize tabs also offers Show Related Tabs for suggestions and Never to disable grouping.

With a browser pane focused, press ⌘L or click the toolbar address to edit the full URL or search Google. Paste a local file URL such as `file:///Users/me/Documents/report.html` to open it in the pane. Return opens it and Escape cancels editing. Use ⌘[ and ⌘] for history, ⌘R to reload and ⌥⌘I to toggle Chromium DevTools in an adjacent pane. After building, launch again with `open target/debug/Roam.app`.

Use ⌘F to find text on the current page. Return or ⌘G advances to the next match. Hold Shift to go backward. Escape closes Find.

Use ⌘B to bookmark a page, ⇧⌘B to search bookmarks, ⌘Y for history, ⇧⌘N for a private window and ⌘J for downloads. See [M5 local data](m5.md).

For [Chrome extensions and Bitwarden](extensions.md), enable **Settings → Startup → Keep website logins between launches** and restart Roam. Use **Extensions → Chrome Web Store** to install or **Manage Extensions** to load an unpacked directory. Click the Bitwarden shield beside the address field to open its popup. Look under the puzzle piece for additional extensions. To autofill, focus the login page and choose **Fill** under **Autofill suggestions** in the [Bitwarden popup](extensions.md#using-bitwarden-in-a-regular-pane).

Use **Roam → Default Browser Settings…** to open Desktop & Dock and select the installed Roam app as your default browser. HTTP and HTTPS links from other apps open in new tabs in the regular window. A fresh launch can use its blank tab. Building Roam leaves your current default unchanged.

In persistent profiles use **Roam → Website Permissions…** to review location and notification decisions. Screen sharing uses Chromium’s picker. See [permission checks](m6.md#checking-website-permissions).

Press ⌥⌘P to review blocked requests, change site protections or add filter lists. See [M6 privacy](m6.md).

Use ⌘K → Git Sync to connect a private repository, review local versions and restore settings. Automatic push starts off. See [M7 Git Sync](m7.md).

**Use test data only.** Normal windows retain history, saved groups, pins, favorites, bookmarks and finished download records. In Settings → Startup, opt into tab restoration or persistent logins independently. Website storage defaults to a disposable profile with mock Keychain. Persistent website storage uses macOS Keychain and may prompt after rebuilds.

Use ⌃⌘T to open a [Ghostty terminal](m10.md) alongside the current pane. Configure the shell in Settings → Terminal.

Use ⌃⌘A to open an [Agent pane](m11.md) with the installed Codex app-server. Choose a working folder in the composer or resume a conversation from History.

Split right with ⌘D, stack below with ⇧⌘D or duplicate the current URL with ⌥⌘D. Click a pane or use ⌥⌘ with the arrow keys to focus it. Its tools appear in the toolbar. Drag dividers to change the proportions. Scrolling stays inside each pane. Press Escape to cancel a drag. Use ⌥⌘A to switch between normal, fast and disabled motion. Press ⇧⌘Return to maximize a pane. Use the same shortcut or the floating button at the top right to restore the layout.

Click Browser, Terminal or Agent in the split chooser. Right-click a pane to split, move, zoom or close it. ⌘= and ⌘− adjust page zoom, terminal text size or conversation text size. ⌘0 resets the size.

Press **⌘,** for [Settings and keyboard shortcuts](m4.md). See [M3 sidebar and tabs](m3.md), [M2 pane controls and measurements](m2.md) and [M1 navigation](m1.md).

## Release build

Run `cargo build --release` from the workspace root to create the ad hoc signed `target/release/Roam.app` alongside the standalone binaries. Quit any running release copy before rebuilding. Open the bundle with `open target/release/Roam.app`.

For daily permission testing, quit the previous release, then run `scripts/package --app-only` and `open target/dist/Roam.app`. This locally signed build has a separate macOS identity from the development app. Quit any other copy using the normal profile before switching so Roam can retain website logins. See [macOS permission checks](m6.md#checking-website-permissions).

Run `scripts/package` for a local Apple Silicon disk image. See the [release checklist](m8.md) and [manual upgrade guide](upgrade.md).

Settings → Startup offers [timed suspension and Memory Saver](m8.md#runtime-behavior). Both are off by default. A crashed renderer can be restarted with ⌘R.

## Check large browser sessions

Run `scripts/check-power target/debug/Roam.app` after building. It restores a temporary 100-tab session with the last tab selected, checks the saved order and measures launch through the first page request and two animation frames. Pass two app bundles and `--runs 5` for alternating comparisons. Use `--history 100000` to seed a larger profile. Summed process group RSS counts shared memory multiple times.

The debug-only `--visit` mode opens every page and checks that all stay live. `--saver` advances the idle clock, checks that a form stays live alongside 12 recent tabs, and revisits a discarded page. Both modes use a local HTTP server. The full visit can use several GiB. Use `--tabs 20` for a smaller check.

## Run the M0 probe

```sh
scripts/m0                    # Build and launch the Rune-composited probe
ROAM_VIEW=native scripts/m0    # Compare native CEF child views
scripts/check-m0              # Four automated launches, requires Python 3
```

The test window has two local, animated Chromium documents and a Rune waveform. Try Pair, Overview, Slide, Zoom and Palette. Click an input to try text entry. The palette is a visual overlap test. Close the window to end the run.

See [M0 measurements](m0.md) for the rendering comparison.
