# Removing Rune while preserving Roam

The reference is the installed macOS release built from the pre-migration tree at `057b7ce`. The same tree was restored in `19c8e0a`. Preserve its appearance, interaction model, shortcuts and profile formats. Compare against that release before merging.

## Ownership

- Rust uses objc2 to run AppKit on the main thread. The window delegate queues document and termination requests. The outer loop pumps Chromium outside AppKit input tracking and drains native actions before arranging views.
- AppKit draws the former Rune shell, including vertical tabs, favorites, pane decorations and the start-page title. Keep the original 1180 × 780 starting size, 52-point toolbar, sidebar density preferences, bundled typefaces, six favorite colors and landscape.
- The existing native toolbar, address editor, horizontal tabs, settings, pane dial, Chromium hosts, terminal and agent controls remain in place. The Swift topic adapter and Objective-C integrations retain their existing roles.
- Close Chrome-created windows as well as pane browsers before releasing CEF. The AppKit root stays registered until the engine stops.
- The old offscreen Rune benchmark is retired. The input and extension fixtures now run through the production browser shell.

## Comparison

Build with `scripts/roam --build-only`. Run each build separately with both `ROAM_DATA_DIR` and `ROAM_CONFIG_DIR` pointing at a fresh disposable directory. Set `remember = false` in its `startup.toml`. Compare the empty window first. Then seed `sidebar.json` in fresh directories with the same data in both builds.

```json
{"saved":[],"pinned":[[true,{"name":"Atlas","url":"https://atlas.invalid/"}],[true,{"name":"Docs","url":"https://docs.invalid/"}],[false,{"name":"Third","url":"https://third.invalid/"}]]}
```

Check window focus and pointer position before comparing. The caret, traffic lights, sidebar hover and close buttons respond to both. Compare the row baselines, selected pill, favorite initials, labels, address field and toolbar groups. Check both sidebar edges, light and dark appearance, Reduce Motion, horizontal tabs, private browsing and narrow windows. Check dragging and VoiceOver actions independently of static captures.

Run packaged checks sequentially to avoid stealing keyboard focus. Use `scripts/check-m0` for text and scrolling, `scripts/check-m5` for profiles, `scripts/check-m9` for navigation and mixed panes, `scripts/check-m10` and `scripts/check-m11` for terminal and agent panes, and `scripts/check-chrome`, `scripts/check-extensions`, `scripts/check-chromium-tabs`, `scripts/check-media` and `scripts/check-web-links` for integrations.
