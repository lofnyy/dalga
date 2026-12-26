# Changelog

## 0.2.0 (25 December 2026)

First public release. Dalga is an updater that you embed in your own program; your users pass updates on to each other, the way a torrent works.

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
