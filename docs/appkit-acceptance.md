# Safari-style AppKit acceptance guide

Numbers follow the [43-item audit](safari-appkit-audit.html). Use a disposable profile for changes to bookmarks, permissions, filters and settings. These are review steps, not a record of manual sign-off.

## Browser window

| Audit | What to try | Expected behavior |
| --- | --- | --- |
| 1–2 | Customize the toolbar, narrow the window, then reopen it. | The window owns the traffic lights. Actions remain reachable through toolbar overflow. |
| 3–4 | Drag and double-click the sidebar divider. Expand groups and move tabs. | The sidebar resizes, resets and keeps selection in sync with the page. |
| 5–6 | Press ⌘L, enter marked text, navigate suggestions, then press Escape. | Editing preserves the draft and keyboard selection. Cancel restores the page address. |
| 7–8 | Reorder horizontal tabs and hover over active and inactive tabs. | The preview leaves typing focus alone. Closing a tab dismisses its preview. |
| 9–13 | Save a tagged bookmark, edit its title, search both libraries and open a menu entry. | The organizer, history, quick search and menus use the saved data. |
| 14–15 | Download a test file, filter the manager, then clear the record. | Progress updates in the list. Clearing a record leaves the file on disk. |
| 16–17 | Rearrange favorites and change the start page background and visible sections. | Choices survive opening another new tab. |
| 18–19 | Open the shield, then edit a filter list in Privacy settings. | Per-site changes and global list management are separate. Invalid input gets feedback. |
| 20 | Open an extension from the toolbar, then quit with its manager open. | The popover targets the selected document and Chromium exits cleanly. |
| 21–22 | Load an unavailable URL and retry. Visit several pages and jump back multiple entries. | Errors are selectable. History belongs to the focused pane. |
| 23–24 | Compare sidebar and tab context menus with the main menus. | Selection, command availability and shortcut labels reflect current state. |
| 25–26 | Resize Settings, filter shortcuts, try a conflicting binding and restore defaults. | Forms stay aligned and conflicts are visible. |
| 27 | Find text at the top of a page in a split and detached pane. | The bar reserves space and dismissal returns page focus. |
| 28–29 | Narrow a pane, use its actions, detach and return it. | Actions stay accessible and the document survives the move. |

## Browser features

| Audit | What to try | Expected behavior |
| --- | --- | --- |
| 30 | Open Share for a public page, inspect the choices and cancel. | The system sharing picker receives a validated web link. |
| 31 | Search Tab Overview, select a result and switch between regular and private sessions. | Selection activates the right tab. Preview images stay in memory and separate by privacy mode. |
| 32–33 | Show the Favorites Bar and add a page to Reading List. | Folders and overflow open menus. Reading List retains read state, without offline copies. |
| 34 | Create a group, restore it, then open a second profile. | Group membership survives restoration. Profiles run in separate processes with separate browser storage. |
| 35 | Open the page menu on an article and toggle Reader. | Reader extracts content locally. Check a short or non-article page too. |
| 36 | Preview printing and save a PDF of a test document. | Output comes from Chromium and excludes Roam window controls. |
| 37 | Change and reset a permission for a disposable site. | The site list reflects changes in the persistent profile. |

## Roam panes

| Audit | What to try | Expected behavior |
| --- | --- | --- |
| 38 | Search terminal output and inspect the directory path. | Find controls and path components remain usable after resizing. |
| 39 | Review Git Sync controls and cancel a destructive operation. | Cancel leaves the repository untouched. |
| 40–41 | Add and remove attachments, switch models and select transcript text during an update. | Composer controls reflect the draft and transcript selection survives updates. |
| 42 | Review concurrent approvals and a secure question. | Decisions stay scoped to their requests and sensitive answers are masked. |
| 43 | Preview a supported local file, inline media and audio. | Quick Look handles supported local files. Inline media retains its own controls. |

Use `scripts/roam --build-only` before `scripts/check-library`. The latter runs against a loopback page and temporary data. Other packaged checks include `scripts/check-m5`, `scripts/check-m9`, `scripts/check-m10`, `scripts/check-m11`, `scripts/check-chrome`, `scripts/check-extensions`, `scripts/check-chromium-tabs` and `scripts/check-media`.
