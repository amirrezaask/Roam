# Chrome extensions in Roam

New regular profiles keep website data and load Bitwarden automatically. For older profiles with temporary storage, enable **Settings → Startup → Keep website logins between launches** and restart. Private windows, secondary launches without the profile lock and temporary sessions stay isolated.

Open the shield, sign in and unlock the vault. Bitwarden offers to save or update logins on supported sites. Confirm the prompt to save. Existing vault preferences and exclusions still apply. Roam disables Chromium password saving and automatic sign-in at startup. Existing Chromium passwords remain on disk and may still appear as fill suggestions.

Roam ships the [Bitwarden OSS Chrome build](https://github.com/bitwarden/clients/releases/tag/browser-v2026.11.2). The build script checks the archive digest and adds its public extension key to keep the same identity when Roam moves. Bundled updates ship with Roam. Existing Web Store installations take precedence and keep their own update path.

- To install, open **Extensions → Chrome Web Store**, choose an extension, click **Add to Chrome** and review the permission request. Chromium installs into Roam’s local profile. If the Store suggests switching browsers, dismiss that suggestion with **Don’t use Chrome**.
- To load a local extension, choose **Extensions → Manage Extensions**, turn on **Developer mode**, click **Load unpacked** and select the folder containing `manifest.json`. Keep that folder in place.
- Use **Manage Extensions** to review access, disable or remove an extension. Disabling persistent website storage leaves the profile on disk.

## Using Bitwarden in a regular pane

Focus a browser pane and click the **Bitwarden shield** immediately left of the address field. Its popup opens over the page. Click outside it to dismiss it. If space is tight, open **More Extensions** (the puzzle piece). Bitwarden comes first, followed by the other enabled extensions with a default popup. The toolbar shows up to four buttons and moves extra actions into the menu. Switching to a terminal or agent hides the extension buttons.

With a persistent profile, focus the page containing the login form, open the shield and choose **Fill** under **Autofill suggestions**. If you upgraded from the prototype, quit Roam completely and reopen it once. Your existing extension and vault settings stay in the profile. Bitwarden may ask you to unlock the vault again.

Roam opens the popup in the same Chromium profile as the page. It does not record the popup as a tab or history visit. Dynamic popup overrides, badges and actions that only listen for clicks are unsupported.

## Tab-backed panes

Persistent profiles use tab-backed panes automatically. Temporary and private profiles still use isolated storage and default to Alloy. For troubleshooting, `ROAM_CHROMIUM_TABS=0 scripts/roam` forces Alloy, which lacks the active tab needed for Bitwarden’s toolbar fill. `ROAM_CHROMIUM_TABS=1` forces tab-backed panes without changing storage or extension access.

Each web pane hosts one real Chromium tab in a frameless child window. Roam still draws its own toolbar, sidebar and split headers. Roam keeps the Chromium window hidden on the start page. When the selected page becomes visible in its pane, Roam activates its Chromium window before focusing the page. That lets the extension query the active tab and message the original document. Roam never needs to read the vault or relay credentials. Chromium sees separate windows, so queries for all active tabs can return multiple results.

In a disposable profile, the official unpacked Bitwarden OSS 2026.11.2 popup connected to a local Vaultwarden test vault. It suggested one saved login for `127.0.0.1`. Choosing **Fill** populated both fields and the test page confirmed both values. With a second split focused on `localhost`, the same form was empty and Bitwarden showed zero suggestions. This was a manual toolbar fill using the keyboard. Automatic fill on page load, inline suggestions and persistence across restarts remain unverified.

Tab-backed panes use native child windows. Page content can disappear while address suggestions, overview or drag overlays are showing. Extension onboarding may open a separate window.

## What runs where

You can also type `chrome://extensions` or paste a Chrome Web Store listing into Roam’s address field. The manager opens a separate window inside Roam. Chromium supplies its tabs, address bar, extension buttons and permission dialogs. The window shares website storage with regular panes. It does not use a Google Chrome profile. [CEF restricts the built-in manager](https://github.com/chromiumembedded/cef/issues/3859) to windows with Chromium controls.

Regular panes keep Roam’s controls. Use the separate window for extension management. Roam’s pane-specific filtering, navigation and history controls apply to regular panes.

## Checks

Run `scripts/check-chromium-tabs` to check the extension profile default without a launch flag. A local Manifest V3 popup checks both current-window and last-focused-window queries across left → right → left, fills synthetic fields on the matching host and verifies the original document survives. It also checks that opening a blank tab and dismissing the address bar keep the child window hidden, then verifies that the extension targets the new tab after navigation. This test needs no vault.

Run `scripts/check-extensions` to exercise a local Manifest V3 extension in the disposable M0 profile. It clicks the native toolbar button, verifies that the popup script runs, checks content-script injection in a regular pane and dismisses the popup before opening the manager and checking shutdown. The fixture uses no credentials.

On 2026-12-29 a separate live test installed Bitwarden from the Chrome Web Store in a disposable, disk-backed Roam test profile. Chromium showed its permission dialog and confirmed installation. The extension appeared in the test profile and Roam shut down normally. A separate test opened and reopened the official Bitwarden OSS 2026.11.2 setup screen from the toolbar using an unpacked build. No vault or account was used.

For the remaining [M13 checks](implementation-plan.md), use a separate persistent test profile and test accounts. Confirm a Store install survives restart, test unlock, save, update and autofill on matching origins, then check rejection on an unrelated origin. Verify extension updates and removal separately. Keep credentials and vault data out of logs, sync and pane inspection.
