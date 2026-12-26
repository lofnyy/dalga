# Integration guide

[Python](#python) · [C#](#c) · [Unity](#unity) · [Node.js and Electron](#nodejs-and-electron) · [C and C++](#c-and-c) · [Rust](#rust) · [Other languages](#other-languages) · [Functions](#functions) · [Status fields](#status-fields)

The steps are the same in every language; the [function table](#functions) lists the function names.

1. **Put the library next to your program:** `swarmpatch.dll` on Windows, `libswarmpatch.so` on Linux, `libswarmpatch.dylib` on macOS.
   All three are in `swarmpatch-<version>.zip` on the [Releases](https://github.com/lofnyy/swarmpatch/releases/latest) page.
2. **Call `start` first,** before your program opens any of its own files. If a new version is waiting to be installed, SwarmPatch
   installs it and reopens the program.
3. **Tell the user about sharing** when `notice` returns a text; see [Sharing notice](#sharing-notice). Until your program has fetched
   this text, SwarmPatch uploads no files to other users.
4. **Add a sharing switch to your settings** and connect it to `set_sharing`. Users who turn it off still receive updates.

That is all you need. Updates download in the background and are installed when the program closes. You can also offer an *Update
now* button: enable it when `ready` returns true, and when it is clicked, call `restart` and close the program as usual.

`start` takes three values:

| Value | Where it comes from |
|---|---|
| App name | You choose it, using `a-z`, `0-9`, `-` and `_`. Pass the same name to `--app` when you publish. |
| Server address | Your update server, for example `https://updates.example.com`. While testing, use `http://127.0.0.1:8787`. |
| Public key | The 64-character text printed by `swarmpatch-cli keygen`. |

If the library is missing or the server can't be reached, your program keeps running. The `error` field of `status` tells you why.

## Sharing notice

Sharing is on by default and uses the user's internet connection, so users need to know about it. `notice` returns this text once per
installation and nothing after that:

> This app shares its updates with other users. While sharing is on, update files are sent to others over your internet connection,
> and they can see your IP address. Only the app's own files are shared. You can turn sharing off in the settings; you will still
> receive updates.

If your program is in another language, use the returned text as a signal and show your own translation.

## Python

Put `python/swarmpatch.py` and the library next to your program. Python 3.10 or later is required.

```python
import swarmpatch

swarmpatch.start("my-app", "https://updates.example.com", "PUBLIC_KEY")
text = swarmpatch.notice()
if text:
    show(text)                          # your own window


def update_now():                       # connect this to a button
    if swarmpatch.restart():
        window.destroy()                # close the program as usual
```

**To support users who don't have Python,** build a single file with PyInstaller. The `dist` folder is what you give to your users
and also what you publish.

```
pyinstaller --onefile --noconsole --add-binary "swarmpatch.dll;." program.py
```

On Linux and macOS, use a colon instead of the semicolon: `"libswarmpatch.so:."` or `"libswarmpatch.dylib:."`. On macOS, PyInstaller
also creates an `.app` folder next to the single file; distribute the single file.

## C#

Add `csharp/SwarmPatch.cs` to your project and put `swarmpatch.dll` in the project folder. Add this to your `.csproj` so that the
library is copied to the output folder:

```xml
<ItemGroup><None Include="swarmpatch.dll" CopyToOutputDirectory="PreserveNewest" /></ItemGroup>
```

The first line of `Main`:

```csharp
SwarmPatch.Start("my-app", "https://updates.example.com", "PUBLIC_KEY");
```

Once your window is open:

```csharp
string text = SwarmPatch.Notice();
if (text != null) MessageBox.Show(text);

updateButton.Click += delegate { if (SwarmPatch.Restart()) Application.Exit(); };
```

**To support users who don't have .NET,** build a single file. The `publish` folder is what you give to your users and also what you
publish.

```
dotnet publish -c Release -r win-x64 --self-contained -p:PublishSingleFile=true
```

SwarmPatch works with .NET 5 and later and with .NET Framework 4.5 and later. The library is 64-bit; in .NET Framework projects, set
the platform target to `x64`.

## Unity

1. Download `swarmpatch-unity-<version>.tgz` from the [Releases](https://github.com/lofnyy/swarmpatch/releases/latest) page.
2. Add it with *Window → Package Manager → + → Install package from tarball*.
3. Add the **SwarmPatch Updater** component to an object in your first scene and fill in its three fields: *App Name*, *Server* and
   *Public Key*.
4. Show the sharing notice and the progress:

```csharp
var updater = GetComponent<SwarmPatchUpdater>();
updater.SharingNotice += text => OpenWindow(text);                   // called once per installation
updater.StatusChanged += status =>                                   // called whenever the status changes
{
    progressBar.value = status.Progress;                             // 0 to 1
    updateButton.interactable = updater.UpdateReady;                 // an update is ready to install
};
updateButton.onClick.AddListener(updater.Restart);                   // "Update now"
sharingToggle.onValueChanged.AddListener(updater.SetSharing);        // turn sharing on or off
```

If you don't subscribe to `SharingNotice`, sharing never starts and everyone downloads from the server. The component does nothing in
the editor; to try it, build the game and publish the build folder. Unity 2021.3 or later is required, with Mono or IL2CPP. Mobile and
console platforms are not supported.

## Node.js and Electron

Add `node/swarmpatch.js` and the library to your program. You don't need an npm package or a build step.

```js
const swarmpatch = require('./swarmpatch');

swarmpatch.start('my-app', 'https://updates.example.com', 'PUBLIC_KEY');
const text = swarmpatch.notice();
if (text) show(text);

// "Update now" button (in plain Node.js, call process.exit() instead)
if (swarmpatch.ready() && swarmpatch.restart()) app.quit();
```

In Electron, call SwarmPatch from the main process. The library can't be loaded from inside an `.asar` archive, so add
`"extraResources": ["swarmpatch.dll"]` to your electron-builder configuration. Updates are off while you develop with `electron .`.
Electron hasn't been tested yet.

## C and C++

```c
#include <stdio.h>
#include "swarmpatch.h"

int main(void) {
    const char *text;
    swarmpatch_start("my-app", "https://updates.example.com", "PUBLIC_KEY", NULL);
    text = swarmpatch_notice();
    if (text) puts(text);
    /* ... your program ... */
    swarmpatch_stop();
    return 0;
}
```

The last argument of `swarmpatch_start` is the program's folder; with `NULL`, SwarmPatch uses the folder of the running program. To
build:

```
cl program.c swarmpatch.dll.lib                                          Visual C++
gcc program.c -L. -lswarmpatch -Wl,-rpath,'$ORIGIN' -o program           Linux
cc program.c -L. -lswarmpatch -Wl,-rpath,@executable_path -o program     macOS
```

Call `swarmpatch_stop` yourself when the program closes. For an *Update now* button, call `swarmpatch_restart()` and close the program
if it returns 1. All text is UTF-8.

## Rust

You don't need a separate file; the updater is compiled into your program.

```toml
[dependencies]
swarmpatch = { git = "https://github.com/lofnyy/swarmpatch", tag = "v0.3.0" }
```

```rust
fn main() {
    if let Err(why) = swarmpatch::start("my-app", "https://updates.example.com", "PUBLIC_KEY", None) {
        eprintln!("updates are off: {why}");
    }
    if let Some(text) = swarmpatch::notice() { println!("{text}"); }
    // ... your program ...
    swarmpatch::stop();
}
```

## Other languages

Any language that can call C functions (Go, Java, Delphi, Lua and so on) can use the library directly; the functions are declared in
[`swarmpatch.h`](../bindings/c/swarmpatch.h). If your program runs through an interpreter on Windows, use
`swarmpatch_set_restart_command` to set the command that reopens it; the Python file does this for you. If you write a binding, please
[contribute](../CONTRIBUTING.md) it.

## Functions

| What it does | C | Python | C# | Node.js | Rust |
|---|---|---|---|---|---|
| Start the updater | `swarmpatch_start` | `start` | `Start` | `start` | `start` |
| Get the sharing notice | `swarmpatch_notice` | `notice` | `Notice` | `notice` | `notice` |
| Turn sharing on or off | `swarmpatch_set_sharing` | `set_sharing` | `SetSharing` | `setSharing` | `set_sharing` |
| Set the upload limit (KiB/s) | `swarmpatch_set_upload_limit` | `set_upload_limit` | `SetUploadLimit` | `setUploadLimit` | `set_upload_limit` |
| Get the status | `swarmpatch_status` | `status` | `StatusJson` | `status` | `status` |
| Is an update ready to install? | `swarmpatch_ready` | `ready` | `Ready` | `ready` | `ready` |
| Install and reopen the program | `swarmpatch_restart` | `restart` | `Restart` | `restart` | `restart` |
| The program is closing | `swarmpatch_stop` | automatic | automatic | automatic | `stop` |

The upload limit is 1024 KiB/s by default; 0 means no limit.

## Status fields

| Field | Meaning |
|---|---|
| `state` | The current state; see the table below |
| `version` | Installed version |
| `new_version`, `notes`, `critical` | Incoming version, its release notes, and whether it is critical |
| `downloaded`, `total` | Bytes downloaded so far and in total, for a progress bar |
| `from_server`, `from_peers`, `uploaded` | Bytes received from the server, received from other users, and sent to other users |
| `peers` | Number of users connected right now |
| `sharing` | Whether sharing is on |
| `notice` | If not empty, the sharing notice has yet to be shown to the user |
| `error` | If something went wrong, the reason |

| `state` | Meaning |
|---|---|
| `off` | Updates are off |
| `checking` | Checking for updates |
| `up_to_date` | Up to date |
| `waiting` | Waiting for its turn to download |
| `downloading` | Downloading |
| `ready` | Ready; installed when the program closes |
| `error` | Something went wrong |
