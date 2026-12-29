# Roam pane interview

[Roadmap](implementation-plan.md) · [Interactive Agent study](agent-study.html)

## Settled in round one

- Browser, Terminal and Agent share the same tiling, focus, motion, zoom, detach and contextual toolbar conventions. Keep tabs and flat tab groups. An Agent pane chooses its working directory in its own UI. No project layer.
- Offer a native type picker on split, dedicated shortcuts and configurable defaults. Command-T still creates an empty browser tab.
- Switching tabs leaves shells and agent runs alive. Quitting ends terminal processes. Preserve Agent conversations independently. Never recreate pane layouts or terminal sessions at launch. If turns are running, confirm quit before interrupting them. Cancelling quit leaves the workspace running.
- Embed Ghostty's engine with Roam-owned UI and configuration. Implement Codex first through its official app-server. Keep the primary interface native with Rust, Rune and AppKit.
- Eventually support terminal links, explicit pane attachments, page inspection and screenshots, terminal interaction, and permission-controlled pane management. The initial agent has no implicit access to sibling panes.
- Safari guides browser chrome, Rex guides motion and tiling, T3 Code guides the Agent composer and conversation. The HTML study simulates controls only. It never runs a command or sends a prompt.

## Evidence and proposed design

The [desktop screenshot](https://t3.codes/_astro/app-desktop.BHuzLVLF_Z6r9qf.webp) separates a narrow conversation column from project and activity rails. The [compact conversation](https://t3.codes/_astro/phone-thread.DHi54SHW_sIVls.webp) and [review](https://t3.codes/_astro/phone-review.DVcH2VSu_Z2tO3lY.webp) are useful references for split widths. Keep the center column. Roam already owns navigation. Defer a dedicated Diff pane. Inline review remains a proposal.

| Inspected source | Implication for Roam |
| --- | --- |
| [ChatComposer](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/chat/ChatComposer.tsx) and [send handling](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/chat/useComposerSend.ts) | Separate ordinary drafts, queued edits and answers to agent questions. Bind asynchronous attachments to the originating draft. Recheck the active turn and approvals after uploads. Preserve first responder, selection and IME composition. |
| [ChatView](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/ChatView.tsx) and [composer surface](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/chat/ComposerSurface.tsx) | Keep prompt editing local. Reserve a stable send position. Anchor approvals above the composer. Let controls compact according to pane width. Never steal the draft or focus when a request arrives. |
| [MessagesTimeline](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/chat/MessagesTimeline.tsx) and [follow logic](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/chat/useTimelineFollow.ts) | Render a window of stable items. Follow new output while at the end. Preserve the reader's anchor on scrolling up, paging history, expanding output, resizing a split and switching tabs. Offer a jump-to-latest action. |
| Installed T3 Code Beta 0.1.11, packaged server, CodexAdapterV2 and protocol router | Route events independently of foreground focus. Separate request IDs in each direction and keep thread, turn and item IDs distinct. Resolve pending approvals against their original requests. Buffer deltas by item and reconcile completions. |

### Codex integration checks

The [official protocol](https://developers.openai.com/codex/app-server/) and generated bindings for the installed CLI are the contract. The local disposable stdio probe verified initialize, initialized and thread/list only. No account, thread history, model turn or external repository was used in that probe.

- Prototype a Rust adapter shared across the panes of one trusted local account. Separate its lifetime from views. Use stdio, explicit capability negotiation, timeouts, supported model discovery and harness-managed sign-in. Handle unsupported versions clearly.
- Choose cwd before starting a thread. Preserve its native ID and resume it. Distinguish reading history from attaching a live thread. Prefer paginated history where offered. Reconcile replay with pending local events before enabling another send.
- A draft, a queued follow-up and a steer are distinct. Use turn/start for a new turn and turn/steer with expectedTurnId for the active turn. Reject stale actions visibly. On interruption wait for the terminal event. On disconnect preserve unsent drafts and reconcile before retrying uncertain sends.
- Test two simultaneous streams, out-of-order approvals, cancellation, session expiry, reconnect during output, stale completion after switching panes and a missing working folder. Never treat a generic permission choice as approval for a different request.
- Keep pane content opt-in and distinguish untrusted web or terminal content from user instructions. Never route a shell transcript, attachment or chat draft through ordinary browser history or Git settings sync.

## Terminal decisions · round three

- **Appearance.** Use a borderless terminal that blends into Roam. The contextual toolbar offers Find, Clear, a clickable working directory and shell label, plus shared pane controls. Directory actions include Show in Finder, Copy Path and Open Agent Here.
- **Configuration.** Expose all terminal preferences in native Settings. Include font family, size, weight, ligatures, line height, letter spacing, cursor shape, blinking and animation, colors, transparency, scrollback, shell, startup commands, environment variables, padding, bell, mouse behavior and keyboard shortcuts. Keep sensitive environment values out of Git Sync.
- **Creation.** Inherit the focused Terminal or Agent pane's local working directory when available. Otherwise start in the user's home directory.
- **Shell integration.** Track directory, running process and exit status. Support dynamic titles, previous-prompt navigation, selecting command output, copying the last command and desktop notifications for long-running commands. Notifications are the only advanced feature selected in round three.
- **Input.** Forward keys to the terminal except explicit Roam shortcuts. Offer temporary passthrough for terminal applications with a visible indicator and an accessible way out.
- **Search.** Place a compact Find field in the upper-right corner of the current pane. Also offer search across live terminal panes in the command palette.
- **Links.** Make Command-click behavior configurable. Open web links in an adjacent Browser pane, files in the chosen external editor and directories in Finder. Allow for a future native preview or editor.
- **Lifecycle.** Keep processes running when switching tabs. Confirm close only when a foreground job is running. On quit, end terminal processes. Do not restore terminal sessions, scrollback, commands, working directories or terminal-specific state. Shell-managed history remains the shell's responsibility.
- **Agent integration, eventually.** Allow explicit selection sharing, last-command and output sharing, opt-in live output, permission-controlled execution in an existing terminal and creation of visible agent terminals. Preserve the source pane identity through every request.

## Agent decisions · questions 13–15

- Each Agent pane displays one active conversation and a built-in subagent activity viewer. Allow opening a subagent in its own pane when the harness exposes an independently accessible thread. Reuse its identity, preserve its link to the parent and avoid starting a second run. Keep activity visible in the parent when promotion is unavailable.
- Dedicated Diff, Editor and other utility panes are future work. Keep them out of the current milestones.
- Switching tabs retains live layouts. Restarting Roam never recreates pane layouts, placeholder tiles or shells. Agent conversations remain available to reopen independently. Existing optional browser tab and group restoration does not restore split geometry.

### Composer and conversation decisions

Open a new Agent pane with an empty composer and history in its contextual toolbar. Switch conversations in place. Discover and resume supported Codex CLI, Desktop and Roam conversations, distinguishing their origins where available. Inherit the focused Terminal or Agent directory when available. Otherwise offer recent directories. Keep the directory selector inside the pane.

Use the installed Codex CLI and its authentication by default. Allow an executable override and verify compatibility. Managed installation comes later. Respect Codex configuration and expose only supported per-conversation overrides within its policy.

- **Composer.** Support file and folder references with `@`, skills with `$`, slash commands, file drops, pasted images, screenshots, attachments, prompt history, voice input and pane references. Keep drafts per conversation, including attachment ownership. Never replace a draft with an incoming question.
- **Controls.** Provide model, effort, permission mode, directory, plan mode, fast mode where supported, context usage, rate limits, attach, send and stop. Use global defaults and preserve thread-specific choices. Compact the footer by pane width. Handle text composition before shortcuts.
- **Sending.** When idle, Enter sends. During a turn, Enter queues and Command-Enter steers. Make bindings configurable. Support editing, removing and reordering queued messages. Distinguish an unsent queue from a request already accepted by Codex.
- **Timeline.** Show active work, fold finished activity into expandable summaries and show inline diffs. Keep code and results selectable. Preserve the reader's scroll anchor and offer a return to live output. Keep approvals and questions above the composer. Dedicated review panes remain deferred.
- **Attention.** Offer configurable macOS notifications, pane/tab/group indicators and a global activity popover listing running agents and pending approvals. Jump to the originating conversation without letting a background event take focus.
- **Quit.** Confirm before interrupting active turns. On confirmation, stop dispatching queued work, interrupt active turns and preserve resumable conversations. Resolve uncertain outcomes with the harness on reopen. Never automatically resend an uncertain message.

## Cross-pane decisions

An Agent composer’s `@` menu groups pane and file results. Rank current-tab panes first, then other tabs and groups. Show type, title and location so duplicate names remain distinguishable. The browser palette retains its existing tab-search behavior.

Attaching a pane creates a **live reference** for that conversation. Show its source and connection state, allow removal and reflect new content on subsequent reads. Scope access to the selected source. When a pane closes or permission is revoked, stop updates and mark the reference unavailable. No automatic rebinding to the next focused pane. A screenshot or selected excerpt is an explicit capture from that live source.

| Capability | Behavior |
| --- | --- |
| Browser context | Attach selections and screenshots. Inspect the DOM, console and network activity under the corresponding grants. |
| Browser interaction | Navigate, click and type in the authorized target. Viewing a page alone never grants control. |
| Terminal | Share selections, the last command and output, or live output. Treat execution in an existing shell and creation of a new visible shell as separate actions. |
| Pane management | Authorize creating, arranging and closing panes separately. Preserve foreground-job confirmation and normal close behavior. |

Offer **Allow once**, **Allow for this conversation**, **Always allow for this working directory and capability**, and **Deny**. Show the requester, directory, target and action before granting access. Make persistent grants reviewable and revocable in Settings. A remembered grant does not attach every pane in the directory. Roam permissions and harness approvals are independent.

Expose the same internal commands through an MCP server and a harness-facing CLI. General external scripting is deferred. See the [architecture](architecture.md#cross-pane-command-routing) and [milestone checks](implementation-plan.md#pane-milestone-acceptance).
