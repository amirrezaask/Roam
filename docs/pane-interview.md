# Ply pane interview

[Roadmap](implementation-plan.md) · [Interactive Agent study](agent-study.html)

## Settled in round one

- Browser, Terminal and Agent share the same tiling, focus, motion, zoom, detach and contextual toolbar conventions. Keep tabs and flat tab groups. An Agent pane chooses its working directory in its own UI. No project layer.
- Offer a native type picker on split, dedicated shortcuts and configurable defaults. Command-T still creates an empty browser tab.
- Switching tabs leaves shells and agent runs alive. Quitting ends terminal processes. Preserve conversation identity and restore layouts. Decide how to handle an in-flight turn at quit separately.
- Embed Ghostty's engine with Ply-owned UI and configuration. Implement Codex first through its official app-server. Keep the primary interface native with Rust, Rune and AppKit.
- Eventually support terminal links, explicit pane attachments, page inspection and screenshots, terminal interaction, and permission-controlled pane management. The initial agent has no implicit access to sibling panes.
- Safari guides browser chrome, Rex guides motion and tiling, T3 Code guides the Agent composer and conversation. The HTML study simulates controls only. It never runs a command or sends a prompt.

## Evidence and proposed design

The [desktop screenshot](https://t3.codes/_astro/app-desktop.BHuzLVLF_Z6r9qf.webp) separates a narrow conversation column from project and activity rails. The [compact conversation](https://t3.codes/_astro/phone-thread.DHi54SHW_sIVls.webp) and [review](https://t3.codes/_astro/phone-review.DVcH2VSu_Z2tO3lY.webp) are useful references for split widths. Keep the center column. Ply already owns navigation. Use an optional review surface for long diffs.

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

### Next decisions

Resolve thread selection and restoration, draft semantics, composer controls, activity disclosure, review layout and Codex session ownership. Follow with Terminal, cross-pane permissions and milestone acceptance criteria. The study is a proposal.
