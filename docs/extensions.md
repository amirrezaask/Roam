# Chrome extensions in Ply

In **Settings → Startup**, turn on **Keep website logins between launches** and restart Ply. Use the main window. Private windows, secondary processes that cannot acquire the profile lock and temporary sessions have no access to the persistent extension profile.

On the first launch with persistent storage, choose **View Bitwarden** or **Skip**. You can reopen the [official listing](https://chromewebstore.google.com/detail/bitwarden-password-manage/nngceckbapebfimnlniiiahkandclblb) from **Extensions → Bitwarden in Chrome Web Store** at any time.

- To install, open **Extensions → Chrome Web Store**, choose an extension, click **Add to Chrome** and review the permission request. Chromium installs into Ply’s local profile. If the Store suggests switching browsers, dismiss that suggestion with **Don’t use Chrome**.
- To load a local extension, choose **Extensions → Manage Extensions**, turn on **Developer mode**, click **Load unpacked** and select the folder containing `manifest.json`. Keep that folder in place.
- Use **Manage Extensions** to review access, disable or remove an extension. Disabling persistent website storage leaves the profile on disk.

## What runs where

You can also type `chrome://extensions` or paste a Chrome Web Store listing into Ply’s address field. The manager opens a separate window inside Ply. Chromium supplies its tabs, address bar, extension buttons and permission dialogs. The window shares website storage with regular panes. It does not use a Google Chrome profile. [CEF restricts the built-in manager](https://github.com/chromiumembedded/cef/issues/3859) to windows with Chromium controls.

Regular panes keep Ply’s controls. Content scripts can run there. Extensions that require Chrome tabs, toolbar actions or active-tab state may only work in the separate window. Use it for extension management. Ply’s pane-specific filtering, navigation and history controls apply to regular panes.

## Checks

Run `scripts/check-extensions` to exercise a local Manifest V3 extension in the disposable M0 profile. It opens the manager, loads the popup document in one pane, verifies content-script injection on a loopback page in another and checks shutdown. The fixture uses no credentials.

On 2026-12-29 a separate live test installed Bitwarden from the Chrome Web Store in a disposable, disk-backed Ply test profile. Chromium showed its permission dialog and confirmed installation. The extension appeared in the test profile and Ply shut down normally. No vault or account was used.

For the remaining [M13 checks](implementation-plan.md), use a separate persistent test profile and test accounts. Confirm a Store install survives restart, test unlock, save, update and autofill on matching origins, then check rejection on an unrelated origin. Verify extension updates and removal separately. Keep credentials and vault data out of logs, sync and pane inspection.
