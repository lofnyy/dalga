<p align="center">
  <img src="docs/images/banner.svg" alt="Dalga: peer-to-peer updates, built into your app" width="100%">
</p>

<p align="center">
  <a href="https://github.com/lofnyy/dalga/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/lofnyy/dalga?label=release&color=2b8f8d"></a>
  <a href="https://github.com/lofnyy/dalga/actions/workflows/test.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/lofnyy/dalga/test.yml?branch=main&event=push&label=tests"></a>
  <img alt="Windows, Linux and macOS" src="https://img.shields.io/badge/Windows_%7C_Linux_%7C_macOS-1f3d55">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-1f3d55"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="docs/integration.md">Integration guide</a> ·
  <a href="docs/publishing.md">Publishing and hosting</a> ·
  <a href="docs/how-it-works.md">How it works</a> ·
  <a href="https://github.com/lofnyy/dalga/releases/latest">Download</a>
</p>

Dalga is an updater that you **embed in your own program**. Only a small first wave of users downloads a new version from your
server; everyone else gets it from other users, the way a torrent works. (*Dalga* is Turkish for *wave*.)

- **Nothing for your users to install.** One small library ships with your program: on Windows, a 774 KB `dalga.dll`.
- **Works with your language.** Ready-to-use files for Python, C#, Unity, Node.js, C, C++ and Rust. Any other language that can call
  C functions works too.
- **Every chunk is verified.** Data that doesn't match the SHA-256 in your signed manifest is never written to disk.
- **Only changes are downloaded.** A small change in a large file doesn't mean downloading the whole file again.
- **Light.** No CPU use while idle, 2 MB of extra memory and 20 ms of extra start-up time (measured on Windows).
- **Easy on the connection.** Uploads slow down by themselves as soon as the user's connection starts to fill up.
- **Safe installs.** Even after a power cut, your program starts as either the old version or the new one, never a mix of both.

## Quick start

> [!NOTE]
> Function and command names are Turkish. The comments below explain them, and the guides list them all:
> [functions](docs/integration.md#functions), [commands](docs/publishing.md#commands).

**1. Download Dalga.** Get `dalga-<version>.zip` from [Releases](https://github.com/lofnyy/dalga/releases/latest). It contains the
library, the language files and `dalga-yayinci`, the command-line tool for publishing. The tool is only for you; your users never
need it.

**2. Create your signing key.** You do this once:

```
dalga-yayinci anahtar
```

It prints a public key, which goes into your program's code, and writes `dalga.secret`, the file that signs your updates. Back up
`dalga.secret` and never share it.

**3. Add Dalga to your program.** Put the library (`dalga.dll`, `libdalga.so` or `libdalga.dylib`) and the file for your
language next to your program, and start Dalga before anything else. In Python:

```python
import dalga

dalga.baslat(                        # start the updater
    "my-app",                        # your app's name
    "https://updates.example.com",   # your update server
    "PUBLIC_KEY",                    # the key from step 2
)
if dalga.bildirim():                 # returns a text once per installation
    show(SHARING_NOTICE)             # tell the user that updates are shared
```

Updates download in the background and are installed when the program closes. For an *Update now* button, call
`dalga.yeniden_baslat()` (restart) and close your program as usual; it reopens as the new version. The guide has a ready-made
[sharing notice](docs/integration.md#sharing-notice).

**4. Publish a version.** Point the tool at the folder you give to your users. For the next version, only the number changes:

```
dalga-yayinci yayinla ./build --uygulama my-app --surum 1.0.0
```

**5. Start the server** next to the `data` folder that step 4 created:

```
dalga-yayinci sunucu
```

No server yet? [Try everything on your own computer](docs/publishing.md#try-it-on-your-own-computer) first.

## Languages

| | File to add | Guide |
|---|---|---|
| **Python** 3.10+, PyInstaller | `python/dalga.py` | [Python](docs/integration.md#python) |
| **C#** (.NET 5+, .NET Framework 4.5+) | `csharp/Dalga.cs` | [C#](docs/integration.md#c) |
| **Unity** 2021.3+ (Mono, IL2CPP) | `dalga-unity-<version>.tgz` | [Unity](docs/integration.md#unity) |
| **Node.js**, Electron | `node/dalga.js` | [Node.js](docs/integration.md#nodejs-and-electron) |
| **C, C++** | `c/dalga.h` | [C and C++](docs/integration.md#c-and-c) |
| **Rust** | the `dalga` crate | [Rust](docs/integration.md#rust) |

## How it works

<img src="docs/images/steps.svg" alt="1: the server sends the update to the first wave. 2: the first wave shares it. 3: everyone gets it from everyone else." width="100%">

1. A small first wave downloads the new version from the server: the users who **keep the program open the longest and share the most**.
2. The first wave passes the chunks on to other users.
3. Everyone completes the update from everyone else. The server steps in for anyone who can't download from other users.

[How it works](docs/how-it-works.md) covers chunking, connections, trust and installation in detail.

## Sharing and privacy

Sharing is on by default. It uses the user's internet connection, and users who connect to each other can see each other's IP
address. Dalga therefore uploads no files to other users until your program has fetched the sharing notice with `bildirim`. Users
can turn sharing off at any time and still receive updates. Dalga doesn't collect names, e-mail addresses or usage data; the guide lists
[what is stored where](docs/how-it-works.md#privacy).

## Tested on

| | Windows | Linux | macOS (Apple silicon) | macOS (Intel) |
|---|:---:|:---:|:---:|:---:|
| Python, PyInstaller, Node.js, C, C# | ✅ | ✅ | ✅ | ✅ |
| Rust | ✅ | ✅ | ✅ | ✅ |
| Unity 6 (IL2CPP) | ✅ | | | |
| Electron | | | | |

GitHub Actions tests the first two rows on every change, and on Apple silicon for every release: real programs start, update
themselves and come back as the new version. Unity was tested by hand. An empty cell means that the code is there but hasn't been
tested yet.

**Over the real internet:** five separate GitHub machines (three Linux, one Windows, one Mac) received a 40 MB update in 11 seconds.
The server sent the file only once; the other four copies went from user to user. On home connections, the time depends on the
users' upload speed.

## Limitations

- Supported systems are Windows 10 and later (x64), Linux with glibc 2.28 or later (x64; for example Ubuntu 20.04 or Debian 10) and
  macOS (Apple silicon and Intel). Mobile and console platforms are not supported.
- The library is larger on Linux (2.9 MB, because it brings its own HTTPS) and on macOS (2.3 MB, because it contains code for both
  processor types).
- On macOS, programs inside `.app` bundles haven't been tested. Changing files inside a signed bundle breaks its signature.
- The program's folder must be writable. `Program Files` is not suitable; `%LOCALAPPDATA%\Programs` is.
- There is no relay server. If two users can't reach each other, for example because both are on mobile networks, they download from
  other users or from the server instead.
- Data sent between users is signed but not encrypted.
- On Windows, a copy of the library installs the update through `rundll32.exe`. Some antivirus programs may flag this as suspicious.
- The released files are not code-signed (Authenticode) or notarized by Apple.
- Until version 1.0, function names and the network protocol may change.

## Contributing

Bug reports and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md). Changes are listed in [CHANGELOG.md](CHANGELOG.md).

## License

[MIT](LICENSE) © lofnyy

The licenses of the open-source components inside the library are in `LISANSLAR.txt` in the download. Include that file when you
distribute your program.
