# Safari comparison · macOS 27.3

**Safari 27.3 provided the visual reference.** I inspected regular and private windows with vertical tabs, including the transition between one and two tabs in a private window. The Safari captures were 1920 × 1050. I checked Roam at its 1180 × 780 starting size and exercised address layout at seven additional widths. Measurements below are in logical points. They describe this Mac’s configuration. Other Safari configurations can differ.

## What changed

| Surface | Safari observation | Roam result |
| --- | --- | --- |
| First tab | The tab list disappears and the field centers in the window. | A single tab hides both layouts, even with multiple panes. The next tab restores the chosen layout. |
| Vertical tabs | The splitter was at 244. The first two row centers were near 78 and 115. The active row had a rounded face and a trailing close control. | The default changed from 400 at 1920 to 244. Regular rows advance 37, starting 8 below the toolbar. Saved widths, density and right placement still work. The rail is capped at 45% of the window. |
| Toolbar | The 52-high toolbar has 36-high capsules. Opening the sidebar places history at x ≈ 252. The trailing group contains Share, New Tab and Tab Overview. | The same geometry applies at the reference size. Split, zoom, terminal and agent commands are in Panes. Downloads, privacy and developer tools are in View. Extensions vary by profile. |
| Address field | In a private window, its center moved from about 958 to 1081 while the field stayed about 784 wide. A search symbol sits just before the insertion point. | At 1920 the field centers at 960 or 1082 with a 784 cap. The editor follows the glass. Narrow windows clamp it between the control groups. Private mode uses a dark field and a separate badge. |
| New tab | ⌘T opens Start Page, selects its star row and focuses search. | Fresh and restored empty tabs use Start Page. The Browser, Terminal and Agent wheel stays available when splitting. |
| Start page | A neutral surface with a left-aligned Favorites section, 72-point tiles spaced 93 apart, and small captions. | The content column is capped at 1096. Saved favorites take precedence over four starter links. The links load only on activation. Plain and System are the defaults. Mountains and Anthropic Sans remain selectable. |
| Selection | The close control follows the active vertical tab. ⌘⇧[ and ⌘⇧] change tabs. | The new default bindings match. Existing keymaps remain intact. Control-Tab and Roam’s preview options still work. |
| Private window | A dark information panel appears above Favorites. | The panel describes Roam’s temporary storage. It makes no claims about Safari or iCloud services. |

## Motion and interruptions

[Replay or scrub through Roam’s sidebar motion](safari-motion.html) at the reference width. The diagram compares Roam’s modeled positions with the observed Safari endpoints.

The durations are Roam settings. The Safari observations establish starting and ending positions. They do **not** establish Safari’s exact timing curve or frame sequence.

| Interaction | Roam behavior at normal speed | Verification |
| --- | --- | --- |
| Sidebar reveal and collapse | 235 ms translation. Reveal opacity reaches full strength in about 153 ms. Reversals read the current presentation. History and the field move with the sidebar. | The live fixture samples intermediate sidebar and field positions moving in the same direction. It checks settling and compares the editor and glass animations on a toggle. |
| Vertical tab insert and reflow | A new row starts 8 points above its destination and fades in. Surviving rows move from their previous positions. | Stable row IDs preserve hover and animation progress across redraws. Dragging, scrolling and resizing bypass row easing. Exact Safari motion remains unmeasured. |
| Horizontal tabs | The strip enters from 12 points above. Changes in tab count crossfade over about 153 ms. | The fixture checks bounds, crowded rendering and close targets. Safari was configured for vertical tabs during the comparison. The final horizontal row still hides immediately. |
| Search and suggestions | Editor opacity takes about 82 ms. The result panel enters over 5 points in about 160 ms. | The fixture checks text retention, keyboard focus, suggestions and control overlap at 540, 610, 779, 780, 899, 900 and 1050. |
| Live pages | A single browser tab arrives at native scale. Split layout changes animate the wrapper. | The loopback fixture checks the page’s existing form value, scroll offset and running timer. Browser frame timing measures page rendering separately from shell motion. |

The default Core Animation curve uses control points (0.19, 0.84) and (0.26, 1). Fast uses a 125 ms base. Motion Off and macOS Reduce Motion select zero duration. Live resizing should stay attached to the pointer.

## Remaining differences

- **Overview** opens a compact, scrollable grid of symbols and titles. It lacks Safari’s page thumbnails and full-window zoom transition.
- **Start Page** has no Safari Reading List, iCloud integration or Edit popover. The starter tiles use local symbols and text. Spacing changes with the number of sections. No Safari browsing data was imported.
- **Web content** runs in Chromium. Page rendering, trackpad history gestures, overscroll, media controls, extension popovers and progress timing can differ. The app retains Roam’s external-link routing, split panes and keyboard commands.
- **Other surfaces** include Roam’s own settings, history, downloads, bookmark management, find controls and permission prompts. These have not been matched screen by screen. Dark-mode appearance and full-screen transitions need a separate comparison.

## Repeat the checks

Use a disposable profile for manual checks. Open a second tab, type a draft, toggle the sidebar twice before it settles, and verify that the insertion point tracks the field. Open Overview, select the first tab, then close the other tab. Repeat with a right sidebar and horizontal tabs. Use Panes → Split Right to check the wheel separately.

Run `scripts/check-m3`, `ROAM_MOTION=fast scripts/check-m3` and `ROAM_MOTION=off scripts/check-m3` on a visible desktop. The live test uses loopback pages and isolated storage. Run `scripts/check-chromium-tabs` for extension state across tab changes.

## Validation results

The final development bundle passed the extended `scripts/check-m9` sequence in all three modes. Its sidebar check detected intermediate positions in Normal and Fast and none in Off. The loopback page recorded a median frame interval of 16.7 ms and a 95th percentile of 17.5–17.6 ms. These are Chromium page measurements. They cannot establish a frame-rate match with Safari.

The Chromium tab fixture passed its start-page, split-page and extension checks. The workspace passed 128 Nextest tests, formatting, Clippy, doctests and dependency checks. The motion study’s replay, scrub and endpoint calculations passed a local JavaScript test. Its final browser rendering was not inspected.
