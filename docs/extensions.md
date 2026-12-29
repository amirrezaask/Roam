# Chrome extensions in Ply

In **Settings → Startup**, turn on **Keep website logins between launches** and restart Ply. Use the main window. Private windows, secondary processes that cannot acquire the profile lock and temporary sessions have no access to the persistent extension profile.

On the first launch with persistent storage, choose **View Bitwarden** or **Skip**. You can reopen the [official listing](https://chromewebstore.google.com/detail/bitwarden-password-manage/nngceckbapebfimnlniiiahkandclblb) from **Extensions → Bitwarden in Chrome Web Store** at any time.

- To install, open **Extensions → Chrome Web Store**, choose an extension, click **Add to Chrome** and review the permission request. Chromium installs into Ply’s local profile. If the Store suggests switching browsers, dismiss that suggestion with **Don’t use Chrome**.
- To load a local extension, choose **Extensions → Manage Extensions**, turn on **Developer mode**, click **Load unpacked** and select the folder containing `manifest.json`. Keep that folder in place.
- Use **Manage Extensions** to review access, disable or remove an extension. Disabling persistent website storage leaves the profile on disk.

## Using Bitwarden in a regular pane

Focus a browser pane and click the **Bitwarden shield** immediately left of the address field. Its popup opens over the page. Click outside it to dismiss it. If space is tight, open **More Extensions** (the puzzle piece). Bitwarden comes first, followed by the other enabled extensions with a default popup. The toolbar shows up to four buttons and moves extra actions into the menu. Switching to a terminal or agent hides the extension buttons.

Ply opens the popup in the same Chromium profile as the page. It does not record the popup as a tab or history visit. A regular pane is not a Chromium tab. In a local test, `chrome.tabs.query({active:true,currentWindow:true})` returned no active page to the popup. Do not rely on the popup to identify the focused site or fill it automatically. Check the site and account before using credentials. Dynamic popup overrides, badges and actions that only listen for clicks are unsupported.

## What runs where

You can also type `chrome://extensions` or paste a Chrome Web Store listing into Ply’s address field. The manager opens a separate window inside Ply. Chromium supplies its tabs, address bar, extension buttons and permission dialogs. The window shares website storage with regular panes. It does not use a Google Chrome profile. [CEF restricts the built-in manager](https://github.com/chromiumembedded/cef/issues/3859) to windows with Chromium controls.

Regular panes keep Ply’s controls. Content scripts can run there. Extensions that require Chrome tabs, toolbar actions or active-tab state may only work in the separate window. Use it for extension management. Ply’s pane-specific filtering, navigation and history controls apply to regular panes.

## Checks

Run `scripts/check-extensions` to exercise a local Manifest V3 extension in the disposable M0 profile. It clicks the native toolbar button, verifies that the popup script runs, checks content-script injection in a regular pane and dismisses the popup before opening the manager and checking shutdown. The fixture uses no credentials.

On 2026-12-29 a separate live test installed Bitwarden from the Chrome Web Store in a disposable, disk-backed Ply test profile. Chromium showed its permission dialog and confirmed installation. The extension appeared in the test profile and Ply shut down normally. A separate test opened and reopened the official Bitwarden OSS 2026.11.2 setup screen from the toolbar using an unpacked build. No vault or account was used.

For the remaining [M13 checks](implementation-plan.md), use a separate persistent test profile and test accounts. Confirm a Store install survives restart, test unlock, save, update and autofill on matching origins, then check rejection on an unrelated origin. Verify extension updates and removal separately. Keep credentials and vault data out of logs, sync and pane inspection.
