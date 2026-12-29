Roam for Apple Silicon · macOS 26 or later

Install

Open the disk image, drag Roam into Applications, eject the image and launch Roam from Applications. Use a notarized build for distribution. Images marked “local” are ad hoc signed development builds. If macOS blocks an image, obtain a signed, notarized release.

Upgrading from Ply

Quit the previous browser first. Back up ~/Library/Application Support/Ply. Roam continues using that folder if no Roam profile exists. Keep the folder in place so saved file paths still work. Install Roam alongside the old bundle and select it again as your default browser if desired. macOS may ask again for permissions or Keychain access.

Update any custom launch scripts to use scripts/roam and the ROAM_ environment prefix. Upgrade all devices before pushing settings. Git sync reads the old branch until the first push creates the roam branch. Older versions will not see further changes.

Upgrade manually

Quit Roam, including private windows. Back up your active profile before replacing the app. New installations use ~/Library/Application Support/Roam. Download the new image from the project's GitHub Releases page and verify its published SHA-256 checksum. Drag Roam into Applications, choose Replace and eject the image. Your profile lives outside the application. Open Roam and check settings and bookmarks. There is no automatic updater.

For a rollback, quit Roam and restore the previous application together with its matching profile backup. Keep backups private. They may include browsing data.
