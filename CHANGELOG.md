# Changelog

## 0.3.0 (26 December 2026)

Dalga is now called **SwarmPatch**, and everything is in English: function names, commands, messages and the source code. This version also fixes a fault that often kept users from connecting to each other.

### Fixed

- **Users now connect to each other when the update server is behind a web proxy,** as in the HTTPS setup that the guide recommends. Programs found out their internet address too late there, so the first connections failed, and many users downloaded from the server instead of from each other. Now they know it within a second.
- **A user who can't be reached is tried again** after 5 seconds, not after a minute.
- **A first wave that nobody can connect to is replaced.** The server picks the next users in line after a few seconds instead of letting everyone wait.
- **A new internet address is reported at once,** for example after changing to another Wi-Fi network, not only with the next regular report.
- **A program that was just reopened can be reached right away.** The server could send the news that someone wants to connect to the old connection, where nobody read it.
- **The server no longer gives local network addresses** to someone who doesn't tell it their own internet address.

### Changed

- **Functions** have English names in every language, such as `start`, `status`, `ready` and `restart` instead of `baslat`, `durum`, `hazir` and `yeniden_baslat`. The guide has the [full list](https://github.com/lofnyy/swarmpatch/blob/main/docs/integration.md#functions).
- **Status fields** are in English too: `state`, `version`, `downloaded`, `total`, `error` and so on.
- **The sharing notice** that you show to your users is now an English text. You can still use your own translation.
- **The command-line tool** is now `swarmpatch-cli`, with the commands `keygen`, `publish`, `serve` and `status`.
- **Files** have new names: `swarmpatch.dll`, `libswarmpatch.so`, `libswarmpatch.dylib`, `swarmpatch.py`, `SwarmPatch.cs`, `swarmpatch.js` and `swarmpatch.h`. The Unity component is called *SwarmPatch Updater*.

### Moving from 0.2.0

- Replace the library and the file for your language, change the function names in your code, and delete the old `dalga.surum` file from your program's folder.
- Programs that were distributed with 0.2.0 can't update themselves to 0.3.0, because the file names and the network protocol have changed. Give those users a new download.
- Your key stays valid. Rename `dalga.secret` to `swarmpatch.secret`, or pass its path with `--key`.

### Known limitations

- Unity has been tested by hand, on Windows only. The Electron file is ready but untested. On macOS, `.app` bundles are untested. Mobile and console platforms are not supported.
- There is no relay server. Users on mobile networks and on some company networks often can't connect to others; they download from the server.
- The files are not code-signed. On Windows, some antivirus programs may flag `rundll32.exe`, which is used during installation. macOS may block the downloaded `swarmpatch-cli` when you first open it; `xattr -d com.apple.quarantine swarmpatch-cli` unblocks it.
- Until version 1.0, function names and the network protocol may change.

## 0.2.0 (25 December 2026)

First public release, under the name Dalga. It is an updater that you embed in your own program; your users pass updates on to each other, the way a torrent works.

### Highlights

- **Nothing for your users to install.** One small library ships with your program (774 KB on Windows). No Visual C++ package, .NET or separate updater program is needed.
- **Ready-to-use language files** for Python (including PyInstaller), C#, Unity, Node.js, C, C++ and Rust.
- **Updates spread in waves.** The users who keep the program open the longest and share the most download a new version from your server; everyone else gets it from other users.
- **SHA-256 verification.** Every chunk is checked against a manifest signed with Ed25519 before it is written to disk.
- **Only changes are downloaded,** even inside large files.
- **Uploads that don't clog the connection.** They slow down as soon as the user's connection starts to fill up.
- **Safe installs.** Even after a power cut, the program starts as either the old version or the new one. Files changed by hand are kept, not lost.
- **Respect for users.** Nothing is uploaded before the sharing notice, and sharing can be turned off at any time.
- **One tool for developers.** `dalga-yayinci` creates your key, publishes versions and runs the server.

### Known limitations

- Function names, commands and program messages are in Turkish; the guides explain the names in English.
- Unity has been tested by hand, on Windows only. The Electron file is ready but untested. On macOS, `.app` bundles are untested. Mobile and console platforms are not supported.
- There is no relay server. Two users who are both on mobile networks can't connect to each other; they download from other users or from the server.
- The files are not code-signed. On Windows, some antivirus programs may flag `rundll32.exe`, which is used during installation. macOS may block the downloaded `dalga-yayinci` when you first open it; `xattr -d com.apple.quarantine dalga-yayinci` unblocks it.
- Until version 1.0, function names and the network protocol may change.
