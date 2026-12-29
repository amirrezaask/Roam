# Roam Agent panes compared with Codex Desktop

Baseline 65ee140 · macOS · GPT-6 Luna Low (shown as Light) · Read only

Two live turns in an isolated Roam profile, starting in a roughly 454-point split and then zooming. The first ran `printf hello` and generated Rust, bullets, code, a table and a link. The follow-up requested nested lists, tasks, emphasis, a quote and a long URL. References were the supplied Codex recording, composer, question, permission and activity screenshots. No live side-by-side Codex capture. Times below refer to the recording. The dedicated sidebar redesign is separate.

**Live** means observed in the running app. **Source** means implementation evidence. **Review** means a product or verification question. These findings are ordered by user impact within each section.

## 1 · Conversation continuity and input

| ID | Evidence and difference | Acceptance test |
|---|---|---|
| 01 | Live. Expand Worked for 14s, then send a new prompt. Jump to latest remained present after completion. The new answer could finish outside the viewport. | Explicit send reveals the new turn. Manual scrolling during streaming still pauses following. |
| 02 | Live. Immediately after Return, the editor cleared and Thinking appeared alone. The prompt appeared later. | Show one pending bubble immediately. Reconcile server echo without duplication. Preserve text and attachments through failure or retry. |
| 03 | Live. With Message Codex focused, ⌘A then Delete removed one character. Repeating ⌘A then typing Z appended Z. Automation may affect selection. | Verify with a physical keyboard and app event tests. Select All, Cut, Undo and Redo must target only the editor. |
| 04 | Live + source. ⇧⌘Return did not zoom or unzoom with the editor focused. The header button worked. macos.m passes Return to the composer even with both modifiers. | Pane shortcut wins. ⇧Return still inserts a newline, ⌘Return still steers. Preserve marked text and draft. |
| 05 | Live. Accessibility order put Thinking before the prompt and the finished work disclosure after the answer. | Screen-reader traversal follows visual chronology even when streaming views are reused. |
| 06 | Source. The pencil replaces draft text after confirmation. It does not restore prior attachments or expose an edit boundary. | Distinguish reuse from editing history. Preserve the original and make attachment behavior explicit. |
| 07 | Source. Non-image input files become path references. A path can outlive the file or be inaccessible to another harness. | Show reference versus embedded content. Report unreadable files before sending. |

## 2 · Work, approvals and state

| ID | Evidence and difference | Acceptance test |
|---|---|---|
| 08 | Live. The pane title and tab repeated a clipped prompt. The working indicator was a small dot. Codex shows a concise title and a progress indicator. | Preserve a readable topic and distinct working, queued, blocked and failed states in narrow panes. |
| 09 | Live + source. Thinking is static and can disappear as soon as another item exists. | Maintain an accessible live status until the turn resolves, including gaps between tools. Respect Reduce Motion. |
| 10 | Source. Groups without an initial summary fall back to Running commands or Tool activity. At 0:27–0:30 Codex uses named steps and concise counts. | Prefer public task titles, preserve individual actions, group adjacent related calls and avoid duplicate summary rows. |
| 11 | Source. The first summary line can become a truncated heading with no way to recover the full single-line text. | Long summaries remain readable through disclosure or accessible detail. |
| 12 | Source. Activity detail uses a common code view even for prose and structured tool payloads. | Separate human summaries from raw output. Preserve full command, status and selectable diagnostics. |
| 13 | Source. Feedback only marks a transient view. Hook stats are session-local. The menu resembles 0:22 but the available data is limited. | Make scope clear before action. Never imply feedback was transmitted or that missing history means no hooks ran. |
| 14 | Live + source. Permission menu has five options and a separate inherited policy, versus three in the reference. Default can conceal the actual reviewer. | Show the effective mode and distinguish inherited policy, explicit override and next-turn changes. Keep read-only available. |
| 15 | Source. Full access uses an orange title with a standard subtitle and leading native check. The reference emphasizes the whole warning and uses a trailing check. | Make unrestricted access unmistakable in both appearances and in compact mode. |
| 16 | Source. The question and approval UI is separate from the composer. The reference shows inline reply, Skip, Send and dictation together. | Exercise free reply, multiple questions, refusal, skip and keyboard focus with a supported harness before claiming parity. |

## 3 · Composer, layout and presentation

| ID | Evidence and difference | Acceptance test |
|---|---|---|
| 17 | Live. The context ring disappeared in the split and returned on zoom. Its help mixed context and rate limits with a bare 168h. | Keep usage reachable at every width. Separate tokens used, quota remaining and reset time. |
| 18 | Source. Usage opens general options. Codex visually separates usage, model and speed. | Give usage a dedicated readout with units and meaningful unavailable states. |
| 19 | Source. Native effort popover has a pointer. Model selection opens a second native menu. At 0:14–0:17 Codex replaces the selector with a single aligned list. | Keep a stable anchor, checked model and clear dismissal path without stacking surfaces. |
| 20 | Source. Fixed slider geometry and tick count depend on model metadata. The recording shows a two-endpoint track for that model. | Test two, five, one and zero supported levels. Never remove valid Luna levels just to match another model. |
| 21 | Live. Empty and one-line drafts reserve a large two-row editor in a narrow split. The reference also has a compact one-line state. | Define compact triggers by usable space and question state. Preserve access to actions and visible draft lines. |
| 22 | Live. Transcript ends at a hard horizontal boundary above the editor. At 0:35–0:40 Codex text scrolls behind a floating composer. | Use a soft edge and bottom inset. Keep final actions clickable and selection unobscured. |
| 23 | Live. The primary blue border surrounds the entire pane while the insertion caret is the main editor focus cue. | Distinguish pane selection, keyboard focus and hover without competing outlines. |
| 24 | Live. Table column widths were equal despite very different content. “type” broke into “typ” and “e T”. Source uses character wrapping. | Prefer word boundaries and content-driven columns. Fall back to labeled fields before words split. |
| 25 | Live. Code was substantially smaller than prose, with a small copy icon tight to the right edge. | Match apparent text scale and provide a generous hit target at all zoom levels. |
| 26 | Live. Inline code uses square background patches with almost no horizontal padding. | Match the rounded, lightly padded inline treatment in the supplied answer screenshot. |
| 27 | Live. Task items exposed both bullet and checkbox markers. Quotes used a literal vertical line. | One task marker per item. Draw a continuous quote rule and preserve source text on copy. |
| 28 | Live. An explicit Markdown link was accessible. The bare URL in the second response exposed no link action. | Detect safe bare links outside code, show destination on hover and support keyboard activation. |
| 29 | Live. Large gap before final response actions. Codex places the controls close to the answer at 0:20. | Align action baseline, timestamp and spacing across text, tables and code endings. |
| 30 | Source. Message actions switch visibility immediately, and repeated copy clicks can cache the temporary checkmark as the original icon. | Hover across controls without flicker. Repeated copies always settle back to Copy. |
| 31 | Live. Native accessibility reported three Unzoom targets and a disclosure described as Forward. | Keep the requested floating unzoom affordance. Give distinct locations clear names and label disclosure state semantically. |
| 32 | Live debug log. Rune reported 120 idle frames in 1.1 seconds and an 18 ms poll. Attribution to the Agent pane is unproven. | Profile release builds against an empty window at rest, while streaming and while resizing. Record idle wakeups and frame times. |

## What worked and what remains unverified

Luna returned both responses. The first command label removed the shell wrapper. The finished work disclosure, syntax colors, explicit link, copy controls, zoom button, read-only menu and Escape focus return were present. Preserve these behaviors.

Before sign-off, replay the same turns in light mode, at larger text sizes and on a physical keyboard. Test actual pointer dragging, IME composition, queue and steer during a long turn, cancellation, offline retry, attachment preview, approval sheets, VoiceOver, transcript search, 100-turn scroll performance and switching harnesses. No inference about untested Codex behavior or production frame rate is intended.

Start with 01–05. Then validate permission state and tool grouping, followed by typography and motion. Reuse Roam pane controls and native menus where they preserve the interaction. Keep browser and terminal layout out of this change.

## Implementation and verification

The numbered rows above describe the original build. This round covers the following changes.

| Findings | Changes and checks |
| --- | --- |
| 01–05 | A local prompt appears before the server echo. Sending resumes following, scrolling away suspends it. Reused native views follow transcript order. Live Luna Low verified prompt order, Select All, pane zoom and sending after expanding work. M11 exercises selection, undo, redo, marked text and scroll anchoring. |
| 06–07 | Reuse copies prior input into the composer and leaves history intact. Drafts distinguish image content from file references. Dispatch rechecks readability. A local check cannot promise a remote harness can access a path. |
| 08–13 | Short topics and state indicators, persistent progress, grouped activities, selectable summaries and command details. Feedback and hook history explicitly describe their local scope. |
| 14–16 | Harness-supplied permission choices retain inherited policy and flag full access. A single free-text question gets an inline editor. Native tests cover free replies, multiple answers, custom choices, decline and skip. |
| 17–23 | Separate usage and quota details, a shared reasoning and model panel, compact editor, focus treatment and a fading transcript edge. Live testing covered the Light slider, model list and Escape. |
| 24–28 | Content-sized tables with a narrow layout, more legible code, inline backgrounds, quotes, tasks and URL detection. A live response exposed a strong span across a table header, now handled before per-cell parsing. |
| 29–31 | Closer actions, hover transitions, repeated copy handling, distinct zoom targets and disclosure roles. Accessibility inspection does not replace a VoiceOver walkthrough. |
| 32 | The shell requests an 8 ms wake during active work and 32 ms at rest. These intervals are scheduling requests, not measured display rates. |

### Release profiling limits

An optimized build with Rune frame logging recorded no new Rune frames in the first three-second empty-window sample (two package-idle wakeups and 270 interrupt wakeups in the host process). A live Luna Low response rendered 12 items and a copyable code block. The trace contained only seven Rune presentations overall and the automation session reset during repeated zoom checks. This sample cannot establish native AppKit streaming or resize frame times, or attribute wakeups to the Agent pane. A synchronized Instruments capture of AppKit and Rune remains open.

### Second pass

The compact composer now budgets space for both queue and stop during a turn. In constrained layouts, dictation moves into Composer options. The usage ring reads the token count and context window directly. It stays visible at the tested composer widths from 342 points up. The native M11 check covers 11 widths from 180 to 958 points, three draft states and both running and resting turns, with bounds and overlap assertions.

A live read-only Luna Low turn produced code and a table while switching from zoom to split. Escape returned focus from usage details to the editor. The ring reported 6.1% for 15,710 of 258,400 tokens. This exposed inconsistent rounding in the popover and an incorrect button role on the noninteractive Thinking label. Both were corrected after the live check.

Code controls now retain their AppKit identity across streaming updates and table layout changes. The fixture checks that a copy button survives 32 text appends and 32 width changes, then disappears when its block goes away. Timings cover synchronous rich-text updates and layout only. They exclude model latency, full-window composition and display presentation.

One packaged Apple Silicon run measured 0.377 ms median and 0.436 ms p95 per append, and 0.429 ms median and 0.517 ms p95 per resize. These are fixture measurements of a single response with code and a table. Run `scripts/check-m11` to repeat the native checks. Do not extrapolate these figures to a frame rate or long conversations.

The previous DMG and the first build of this pass both failed the terminal floating-unzoom check. In a diagnostic run, Rust had changed zoom state but the native floating button was absent. Zoom now applies the current workspace geometry and toolbar to AppKit during the command. The normal view pass shares the same tile placement function. The browser fixture checks the target ID and zoom state in addition to the original 350 ms presentation and intermediate-frame assertions.

### Desktop comparison · 29 December 2026

The installed desktop theme and type settings, desktop layout values and earlier recording notes guided this pass. The native comparison renders show Roam before and after the changes. Direct inspection of the running Codex window was unavailable, so exact visual and motion parity remains unverified.

- The reading column uses a 768-point cap with up to 16 points of inset on each side. The composer, question card and transcript share the column. Default prose is 14 points with a 22-point line height. Code is 12 points. The dark pane uses #181818.
- At 420 points the sample shell command fits on one line. The inline flag stays together at the wrap boundary. A compact composer is 48 points high. A two-line draft during a turn exposes Queue and Stop together. Short stacks can scroll through questions and input controls independently of the conversation.
- A jump follows the current destination at display cadence. Manual scrolling, changing the thread or sending a prompt cancels it. Expanding work reveals the new rows without animating the entire history. Normal, Fast and Off follow the workspace motion setting. Reduce Motion takes precedence.
- The 100-turn fixture appends 20 updates while reading earlier messages. It checks the reading position and selected text through completion, then tests an intermediate jump position and both destinations. Reusing measurements for unchanged rows brought one debug run from 5.303 ms median and 5.575 ms p95 to 0.968 ms median and 1.282 ms p95. This measures native model application with synthetic turns. It excludes transport, GPU composition and display presentation.

To capture the four native states in both appearances at 420 and 1120 points, set `ROAM_AGENT_RENDERS` to an existing absolute output directory and run `scripts/check-m11`. The output is 16 PNG files from the offline fixture. The fixture uses a standalone pane header. Split panes in the application use the shared workspace header. Use a live capture to judge transition timing, focus rings and pointer movement.

The live composer probe changes a focused draft to five lines and back. It checks the animation on the background layer and the first responder. Observed durations were 169 ms in Normal, 90 ms in Fast and zero in Off. The editor translates separately so text keeps its native scale. The Rust bridge now batches dirty sessions at 16–32 ms intervals based on the previous serialization and native update cost. A clean poll never starts a new delay. These intervals describe scheduling, not measured frame rates.
