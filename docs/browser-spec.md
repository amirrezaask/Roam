# Roam · Product specification 1.0

Interview complete. This specification defines the first release and explicitly deferred work. See the [M0 integration results](m0.md) for what has been verified.

[Technical architecture](architecture.md) · [Implementation plan](implementation-plan.md) · [Offline interaction study](canvas.html)

## Product
An open-source, keyboard-first macOS workspace with Browser, Terminal and Agent panes. Launch and browse without a browser account. Keep the interface unobtrusive and familiar to macOS users.

## Browser window
- Default visual direction is borderless, edge-to-edge page content. Avoid a decorative frame.
- Offer three sidebar behaviors. Keep it visible and collapsible, hide it until hover or shortcut, or reveal it only by shortcut.
- The focused pane supplies contextual toolbar actions and shortcuts. Keep tab groups, new tab, split and unzoom in stable positions. Browser panes offer navigation, search and inspection. DevTools offers a close action. Every future pane type defines its own controls.
- Use Safari as the visual and interaction reference for browser panes. Show the focused site in the toolbar. Clicking it or pressing ⌘L selects the full address in place, with local suggestions below. Escape or an outside click cancels editing. Keep other pane types’ own toolbar tools.
- Use conventional, extensively customizable macOS shortcuts. Provide a polished shortcut editor in Settings. Assign alternative bindings for Bookmark and Save Page.

## Tabs and sessions
- Group related browser tabs into collapsible topics automatically in both layouts. Offer suggestion-only and off modes. Preserve the active pane when a topic collapses.
- Start fresh by default. Browser tab and group restoration is opt-in. Never restore split layouts or Terminal sessions at launch. Preserve Agent conversations independently of panes.
- Keep tabs until explicitly closed during a session. No automatic archival.
- Keep searchable, tag-based bookmarks separate from pinned tabs.
- Use AppKit controls and shared glass toolbar groups on macOS. Default to system appearance and vertical tabs. In horizontal mode hide the sidebar, show tabs in a full-width row below the toolbar and offer a native tab picker. Hide both tab bars while only one tab is open. Keep the toolbar and reclaim the tab bar space for the page. Both layouts show site favicons and distinct terminal and agent icons. In vertical mode place the sidebar on either side. Order sections as favorites, pinned tabs, tab groups and ungrouped tabs. Keep New Tab in the toolbar. Show a custom tab name and pane count for multi-pane tabs.
- Support group names, colors, icons, collapse and expand, drag reordering, closing a whole group, saving for later and opening in another window. Defer nesting.
- Persist favorites, pinned tabs, bookmarks, saved groups, history and persistent website logins. By default discard regular tabs, unsaved groups and pane layouts on restart. Respect site cookie expiration.
- No separate user profiles. Offer dedicated private windows only.
- Make ⌃Tab configurable between immediate switching and a visual preview switcher ordered by recent use or sidebar position.

## Multiplexing and pane types
Aim for Rex-style keyboard-driven tiling, including multi-pane layouts, directional focus, moving, swapping, resizing and temporarily zooming a pane. Use Rex as the reference for layout, transitions, responsiveness, pane management, native appearance and pane title bars. Verify title bar details against Rex.
- Web is the default pane type and uses Chromium via CEF in the browser-engine crate.
- Support additional pane types implemented in the application source. A pane must be able to render directly with the GPU without depending on a DOM or JavaScript. Browser, Terminal and Agent are first-class peers. Terminal links open in an adjacent browser pane. See the [pane interview](pane-interview.md).
- Keep third-party pane registration out of initial releases. The Wasm extension API is separate.
- Each tab owns one layout. Each pane holds one item. With multiple pane types, offer a native split picker, configurable defaults and direct customizable shortcuts. ⌘T still creates an empty browser tab.
- Click a pane or use a focus shortcut to select it. Pointer movement never changes the active pane. Highlight the focused pane with a thin accent border and dim inactive panes slightly.
- ⌘W closes the focused pane. Its sibling expands to fill the gap. Closing the last pane closes the tab.

## Terminal and Agent

The [pane specification](pane-interview.md) defines the first-party integrations. Roam owns windows, controls and multiplexing. CEF renders web pages, Ghostty powers terminals and the official Codex app-server powers Agent conversations. Use tabs and flat groups without a project layer.

Keep shells and turns active across tab switches. Confirm quit before interrupting active turns. Preserve conversations independently of layouts. Never restore terminal sessions. Offer configurable notifications, activity indicators and a global activity popover.

Use [live pane references](pane-interview.md#cross-pane-decisions) across tabs and groups, prioritizing the current tab. Require scoped grants for inspection, interaction and layout changes. Keep grants, drafts, conversation content and terminal output out of Git Sync.

## Layout and interaction
- Use manually arranged columns that always fit the available window width. Stack panes vertically within each column. This supersedes arbitrary recursive splits. No automatic layout presets.
- Support swap, move, rotate, equalize, zoom, extract to tab, merge from tab, detach to window, duplicate URL and undo pane close. Zoom fills the content area and hides siblings until restored.
- Resize by dragging dividers or using incremental keyboard commands. Double-click a divider to equalize.
- Drag a header onto a pane to split or swap, onto a sidebar tab to merge, into empty sidebar space to create a tab, or outside the window to create a window.
- Keep keyboard focus during pointer movement and animations. Freeze underlying focus while the palette is open.
- Rex-style headers show favicon, domain and pane controls. Allow configurable gaps and corner radii.
- Default to expressive, fluid motion. Offer faster transitions and an option to disable animation.

## Navigation and commands
- Center the ⇧⌘P command palette in the window. Keep browser address editing in the toolbar. Accept URLs and Google searches by default. Allow changing engines and defining search aliases. Support > commands, @ open tabs, # tab groups and ! aliases such as !gh, !yt and !w.
- ⌘T immediately selects an empty tab and focuses the toolbar address. ⌘Enter forces a new tab. ⌘F searches the current page with Chromium. Return or ⌘G advances through matches and Shift reverses direction.
- By default, plain clicks navigate in place for same-site links and open an independent new pane for external links. Make this policy configurable. ⌘Click opens a new tab and ⌥Click uses the current pane. No Peek. Make placement configurable. New panes always receive focus and own independent navigation histories. Never automatically reuse a child pane. Defer pane locking.
- Centralize browser actions in a command registry shared by the palette, shortcuts and menus. Plan for third-party command contributions later.
- Default bindings are ⌘T empty tab, ⌘L edit focused URL, ⇧⌘P commands, ⌘⇧T restore closed tab or pane, ⌘D split right, ⌘⇧D split down, ⌘⇧Enter toggle zoom, ⌘W close focused pane, ⌘⇧W close tab and ⌘S toggle sidebar.

## Canvas and shortcuts
- Distribute available space proportionally across columns and within each stack. Allow arbitrarily small splits. Preserve manual proportions on window resize. Keep all tiles in view and send scrolling directly to the page. Wrap directional focus at boundaries. Keep pane overview disabled. Limit optional inactive-tab suspension to eligible browser content. Never suspend a shell or agent run on tab switch. Measure resource costs and verify CEF behavior. Restore the exact layout and previous focused pane when switching back to a tab.
- Shortcut settings support recording by pressing keys, search by command or chord, conflict detection and resolution, multiple bindings per command, resets by command or category and full reset, keymap import and export, and context-specific bindings. Display shortcuts in palette results.

## Privacy and blocking
Disable telemetry and remote search suggestions by default. Crash reports are opt-in. Block third-party cookies, ads and trackers by default. Prefer HTTPS. Keep history local by default. No browser account.
Use Brave’s adblock-rust with configurable filter lists, automatic list updates, cosmetic filtering and per-site exceptions.
Offer the official Bitwarden Chrome Web Store listing once per persistent profile. Installation requires user confirmation. Support Chrome Web Store installs and unpacked extensions through Chromium’s manager. Keep temporary and private sessions isolated. Test unlock, autofill and updates in M13. See [Chrome extensions](extensions.md).

## Git integration
Let the user connect a Git repository and automatically commit every settings change. History support is a future feature. Use existing Git authentication, pull at startup, allow manual sync and optionally push automatically while connected. Surface conflicts without silent overwrites and support restoring earlier versions. Include config.toml, keybindings.toml, themes, bookmarks, saved tab groups and filters. Exclude credentials, cookies, tokens and private data. Future history sync requires separate opt-in.

## Settings and appearance
Follow Rex for typography, spacing, materials and animation. Provide a dedicated native-style Settings window backed by TOML. Support system, light and dark modes, accents, custom color schemes, fonts and sizes, sidebar blur and transparency, density, pane geometry, motion speed and theme import/export.

## Performance and delivery
Prioritize input latency, display-rate motion and scrolling, fast tab and pane changes, startup, memory, battery and bundle size in that order. Keep visited pages live by default. Offer timed suspension and Memory Saver as independent opt-ins for inactive tabs. Keep every pane of the active tab running. Preserve saved background tabs without launching their pages until selection.
Distribute a DMG via GitHub Releases. Use MIT for original code and retain third-party licenses and notices. Target Apple Silicon only on macOS 26 Tahoe or later. Updates are manual. No updater or update notifications in the initial release.

## Third-party Wasm extensions — deferred entirely
No public SDK, runtime or extension-specific interfaces in the first release. Later, benchmark runtimes before selecting one. Support local Wasm files, packages with manifest and assets, and GitHub releases.
Plan permission-controlled access to commands, shortcuts, tabs, pane layout, navigation, request filtering, content scripts, storage, sidebar items, declarative Rune UI, clipboard, authorized directories, HTTP and notifications. No third-party pane types initially.
Future developer tooling includes a Rust SDK, versioned WIT interfaces, local hot reload, logs, debugging, examples, resource limits and permission controls.

## Browser tools
Provide standard Chromium DevTools. Downloads open in a floating popover with a dedicated management view. Show progress, completion and failures there. Keep private download records out of normal history.

## Architecture to validate
Use Rust, Anomaly Rune for UI and Chromium via CEF in the browser-engine crate. Avoid direct objc2 use in application code. Transitive use is acceptable. Validate mixed Chromium and GPU surfaces in one window, clipping, focus and palette overlays before choosing a rendering approach.
