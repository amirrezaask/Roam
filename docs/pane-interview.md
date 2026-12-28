# Ply pane interview

[Roadmap](implementation-plan.md) · [Interactive Agent study](agent-study.html)

## Settled in round one

- Browser, Terminal and Agent share the same tiling, focus, motion, zoom, detach and contextual toolbar conventions. Keep tabs and flat tab groups. An Agent pane chooses its working directory in its own UI. No project layer.
- Offer a native type picker on split, dedicated shortcuts and configurable defaults. Command-T still creates an empty browser tab.
- Switching tabs leaves shells and agent runs alive. Quitting ends terminal processes. Preserve Agent conversations independently. Never recreate pane layouts or terminal sessions at launch. Decide how to handle an in-flight turn at quit separately.
- Embed Ghostty's engine with Ply-owned UI and configuration. Implement Codex first through its official app-server. Keep the primary interface native with Rust, Rune and AppKit.
- Eventually support terminal links, explicit pane attachments, page inspection and screenshots, terminal interaction, and permission-controlled pane management. The initial agent has no implicit access to sibling panes.
- Safari guides browser chrome, Rex guides motion and tiling, T3 Code guides the Agent composer and conversation. The HTML study simulates controls only. It never runs a command or sends a prompt.

## Evidence and proposed design

The [desktop screenshot](https://t3.codes/_astro/app-desktop.BHuzLVLF_Z6r9qf.webp) separates a narrow conversation column from project and activity rails. The [compact conversation](https://t3.codes/_astro/phone-thread.DHi54SHW_sIVls.webp) and [review](https://t3.codes/_astro/phone-review.DVcH2VSu_Z2tO3lY.webp) are useful references for split widths. Keep the center column. Ply already owns navigation. Defer a dedicated Diff pane. Inline review remains a proposal.

| Inspected source | Implication for Ply |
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

- **Appearance.** Use a borderless terminal that blends into Ply. The contextual toolbar offers Find, Clear, a clickable working directory and shell label, plus shared pane controls. Directory actions include Show in Finder, Copy Path and Open Agent Here.
- **Configuration.** Expose all terminal preferences in native Settings. Include font family, size, weight, ligatures, line height, letter spacing, cursor shape, blinking and animation, colors, transparency, scrollback, shell, startup commands, environment variables, padding, bell, mouse behavior and keyboard shortcuts. Keep sensitive environment values out of Git Sync.
- **Creation.** Inherit the focused Terminal or Agent pane's local working directory when available. Otherwise start in the user's home directory.
- **Shell integration.** Track directory, running process and exit status. Support dynamic titles, previous-prompt navigation, selecting command output, copying the last command and desktop notifications for long-running commands. Notifications are the only advanced feature selected in round three.
- **Input.** Forward keys to the terminal except explicit Ply shortcuts. Offer temporary passthrough for terminal applications with a visible indicator and an accessible way out.
- **Search.** Place a compact Find field in the upper-right corner of the current pane. Also offer search across live terminal panes in the command palette.
- **Links.** Make Command-click behavior configurable. Open web links in an adjacent Browser pane, files in the chosen external editor and directories in Finder. Allow for a future native preview or editor.
- **Lifecycle.** Keep processes running when switching tabs. Confirm close only when a foreground job is running. On quit, end terminal processes. Do not restore terminal sessions, scrollback, commands, working directories or terminal-specific state. Shell-managed history remains the shell's responsibility.
- **Agent integration, eventually.** Allow explicit selection sharing, last-command and output sharing, opt-in live output, permission-controlled execution in an existing terminal and creation of visible agent terminals. Preserve the source pane identity through every request.

## Agent decisions · questions 13–15

- Each Agent pane displays one active conversation and a built-in subagent activity viewer. Allow opening a subagent in its own pane when the harness exposes an independently accessible thread. Reuse its identity, preserve its link to the parent and avoid starting a second run. Keep activity visible in the parent when promotion is unavailable.
- Dedicated Diff, Editor and other utility panes are future work. Keep them out of the current milestones.
- Switching tabs retains live layouts. Restarting Ply never recreates pane layouts, placeholder tiles or shells. Agent conversations remain available to reopen independently. Existing optional browser tab and group restoration does not restore split geometry.

### Next decisions

Agent questions 1–12 are recommendations awaiting confirmation, with dedicated utility panes deferred. Resolve cross-pane permissions, in-flight work at quit, the passthrough escape shortcut and milestone acceptance criteria. The Agent study is a proposal.
