# Roam · Technical architecture

[Product specification](browser-spec.md) · [Milestones](implementation-plan.md)

Rust workspace for Apple Silicon on macOS 26+. Rune owns the shell. The browser-engine crate owns Chromium Embedded Framework integration. Keep direct objc2 use out of application code. Transitive dependencies may use it. The boundaries below are an implementation proposal. Create crates as their responsibilities become substantial.

See the [M0 rendering decision and evidence](m0.md).

## Ownership

| Crate | Responsibility |
| --- | --- |
| app | Startup, windows, session lifetime, dispatch and coordinating services |
| ui | Rune views, Rex-inspired styling, animations, settings window and accessibility |
| browser-engine | CEF startup and shutdown, helper processes, browser instances, rendering bridge, navigation callbacks, request contexts, DevTools and downloads |
| panes | Identifiers, lifecycle, input and rendering contracts for first-party pane types |
| multiplexer | Columns, vertical stacks, focus, proportional sizing, zoom, overview and geometry |
| commands | Stable action IDs, availability, shortcut resolution and conflict detection |
| storage | SQLite migrations, local history, bookmarks, saved groups and opt-in session data |
| config | Typed TOML settings, defaults, validation, migration and atomic writes |
| privacy | Permission decisions, adblock-rust filtering, site exceptions and list updates |
| sync | Git repository mapping, change commits, pulls, optional pushes, conflicts and restoration |

## First-party pane boundaries

Roam owns native UI, windows, keyboard routing and multiplexing. Keep one layout tree for all pane types. Moving, zooming or hiding a pane preserves its live engine or harness connection. Each pane contributes its own toolbar actions and input handling.

| Pane | Integration boundary |
| --- | --- |
| Browser | The browser-engine crate hosts CEF and owns web navigation and rendering. |
| Terminal | Embed the Ghostty library for terminal behavior and rendering. Roam supplies the containing view, settings and all splits. Validate the embedding API and shell lifecycle in an isolated probe. |
| Agent | Roam renders the composer and conversation. An adapter speaks the official harness protocol, starting with Codex app-server. Keep pane IDs distinct from harness thread, turn and request IDs. |

See the [pane interview](pane-interview.md) for product decisions.

## Cross-pane command routing

Route the local MCP server and harness CLI through the same Rust command dispatcher. Bind each call to the actual harness connection, conversation, working directory, action and stable target ID. Authenticate the caller independently of arguments supplied by a model. Keep the CLI scoped to the harness integration for now.

Check grants before dispatch and again when a queued action runs. Consume one-shot grants once. End conversation grants with the conversation. Key durable grants by canonical working directory and capability. Recheck access after directory changes, navigation across origins and target replacement. Fail closed on ambiguous identity. Never let a grant override Codex policy or cross the private-window boundary.

Live references follow a stable pane across moves. Bound and coalesce updates, keep source labels and treat external content as data. Remove subscriptions on detach from the conversation, revocation or source destruction. Avoid exposing credentials, cookies and authorization headers in inspection output. Report stale targets instead of falling back to focus.

Aggregate status from the turn and pending-request records. Deduplicate attention events across the popover, badges and native notifications. Route approval responses to their original request, including after a pane move. On quit, collect confirmation before destructive actions. If cancelled, leave processes and requests intact.

## State and events

A window contains tabs, optionally organized into groups. A tab owns an ordered list of columns, a focused pane ID, and optional zoom target. Columns own a relative width and a nonempty vertical stack with relative heights. A pane belongs to exactly one tab. A browser pane owns its navigation history. Use stable IDs so moving a pane preserves live content.

1. Map a keyboard, pointer, menu or palette event to a command with an explicit target. Resolve modal focus before browser accelerators. Forward unhandled input to the focused pane.
2. Apply layout operations to the model. Remove empty columns and close a tab after its final pane closes. Do not select a new target solely because animation moved content under a stationary cursor.
3. Compute rectangles and clipping independently of web content. Rune animates transitions. Send viewport size, scale and visibility changes through the pane interface.
4. Route browser events by pane ID. Ignore stale callbacks after closure. Keep CEF handles inside browser-engine and avoid blocking input on disk or Git operations.

[M2 layout convention](m2.md) — left/right inserts a neighboring column and up/down splits the current stack. Closing the last item in a column removes the column. Remaining columns share the available width in proportion to their weights.

## Rendering decision for M0

Compare embedding native CEF views with offscreen rendering into a composited Rune surface. Test both against the same scrolling, clipping, overlap and input cases. Record whether each path can keep a floating palette above web content and move multiple surfaces without visible tearing. Measure copies, latency, frame times and memory. Do not assume GPU sharing or native view hosting works until demonstrated.

A first-party pane needs lifecycle, focus, input, sizing, drawing or surface attachment, title and available actions. Verify the abstraction with a small GPU test surface. M2 supports browser panes and their attached DevTools inspectors. The shell selects toolbar actions by focused pane kind. Keep shared window and layout commands stable, and gate pane-specific shortcuts with the same focus rules. Avoid DOM assumptions in the multiplexer. Defer the third-party Wasm runtime and public interface.

## Data boundaries

- Separate normal and private browser contexts. Release private data with the last private window. Never send private URLs to normal history, saved sessions, Git or crash reports.
- Treat the normal browser store, settings and the optional Git checkout as distinct stores. Export only approved configuration, themes, filters, keymaps, bookmarks and saved groups. Exclude live browser state. Test with sentinel secrets and private URLs before enabling pushes.
- Commit a completed edit once. Preserve local changes on failed pulls or pushes. Pause on conflicting edits and offer explicit resolution. Restore by creating a new commit. Avoid rewriting remote history.
- Keep the official Bitwarden extension experiment independent of future Wasm support. Document which CEF features it actually needs before promising compatibility.
