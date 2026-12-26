# Integration guide

[Python](#python) · [C#](#c) · [Unity](#unity) · [Node.js and Electron](#nodejs-and-electron) · [C and C++](#c-and-c) · [Rust](#rust) · [Other languages](#other-languages) · [Functions](#functions) · [Status fields](#status-fields)

The steps are the same in every language. Function names are Turkish; the [function table](#functions) shows what each one does.

1. **Put the library next to your program:** `dalga.dll` on Windows, `libdalga.so` on Linux, `libdalga.dylib` on macOS. All three are
   in `dalga-<version>.zip` on the [Releases](https://github.com/lofnyy/dalga/releases/latest) page.
2. **Call `baslat` (start) first,** before your program opens any of its own files. If a new version is waiting to be installed,
   Dalga installs it and reopens the program.
3. **Tell the user about sharing** when `bildirim` (notice) returns a text; see [Sharing notice](#sharing-notice). Until your program
   has fetched this text, Dalga uploads no files to other users.
4. **Add a sharing switch to your settings** and connect it to `paylasim` (sharing). Users who turn it off still receive updates.

That is all you need. Updates download in the background and are installed when the program closes. You can also offer an *Update
now* button: enable it when `hazir` (ready) returns true, and when it is clicked, call `yeniden_baslat` (restart) and close the
program as usual.

`baslat` takes three values:

| Value | Where it comes from |
|---|---|
| App name | You choose it, using `a-z`, `0-9`, `-` and `_`. Pass the same name to `--uygulama` when you publish. |
| Server address | Your update server, for example `https://updates.example.com`. While testing, use `http://127.0.0.1:8787`. |
| Public key | The 64-character text printed by `dalga-yayinci anahtar`. |

If the library is missing or the server can't be reached, your program keeps running. The `hata` (error) field of `durum` (status)
tells you why.

## Sharing notice

Sharing is on by default and uses the user's internet connection, so users need to know about it. `bildirim` returns a text once per
installation and nothing after that. The text itself is in Turkish. In other languages, use it as a signal and show your own
wording, for example:

> This app shares its updates with other users. While sharing is on, update files are sent to others over your internet connection,
> and they can see your IP address. Only the app's own files are shared. You can turn sharing off in the settings; you will still
> receive updates.

## Python

Put `python/dalga.py` and the library next to your program. Python 3.10 or later is required.

```python
import dalga

dalga.baslat("my-app", "https://updates.example.com", "PUBLIC_KEY")
if dalga.bildirim():
    show(SHARING_NOTICE)                # your own window


def update_now():                       # connect this to a button
    if dalga.yeniden_baslat():
        window.destroy()                # close the program as usual
```

**To support users who don't have Python,** build a single file with PyInstaller. The `dist` folder is what you give to your users
and also what you publish.

```
pyinstaller --onefile --noconsole --add-binary "dalga.dll;." program.py
```

On Linux and macOS, use a colon instead of the semicolon: `"libdalga.so:."` or `"libdalga.dylib:."`. On macOS, PyInstaller also
creates an `.app` folder next to the single file; distribute the single file.

## C#

Add `csharp/Dalga.cs` to your project and put `dalga.dll` in the project folder. Add this to your `.csproj` so that the library is
copied to the output folder:

```xml
<ItemGroup><None Include="dalga.dll" CopyToOutputDirectory="PreserveNewest" /></ItemGroup>
```

The first line of `Main`:

```csharp
Dalga.Baslat("my-app", "https://updates.example.com", "PUBLIC_KEY");
```

Once your window is open:

```csharp
if (Dalga.Bildirim() != null) MessageBox.Show(SharingNotice);

updateButton.Click += delegate { if (Dalga.YenidenBaslat()) Application.Exit(); };
```

**To support users who don't have .NET,** build a single file. The `publish` folder is what you give to your users and also what you
publish.

```
dotnet publish -c Release -r win-x64 --self-contained -p:PublishSingleFile=true
```

Dalga works with .NET 5 and later and with .NET Framework 4.5 and later. The library is 64-bit; in .NET Framework projects, set the
platform target to `x64`.

## Unity

1. Download `dalga-unity-<version>.tgz` from the [Releases](https://github.com/lofnyy/dalga/releases/latest) page.
2. Add it with *Window → Package Manager → + → Install package from tarball*.
3. Add the **Dalga Güncelleyici** component to an object in your first scene and fill in its three fields: *Uygulama* (app name),
   *Sunucu* (server address) and *Acik Anahtar* (public key).
4. Show the sharing notice and the progress:

```csharp
var dalga = GetComponent<DalgaGuncelleyici>();
dalga.PaylasimBildirimi += _ => OpenWindow(SharingNotice);           // called once per installation
dalga.DurumDegisti += status =>                                      // called whenever the status changes
{
    progressBar.value = status.Oran;                                 // 0 to 1
    updateButton.interactable = dalga.GuncellemeHazir;               // an update is ready to install
};
updateButton.onClick.AddListener(dalga.YenidenBaslat);               // "Update now"
sharingToggle.onValueChanged.AddListener(dalga.PaylasimAyarla);      // turn sharing on or off
```

If you don't subscribe to `PaylasimBildirimi`, sharing never starts and everyone downloads from the server. The component does
nothing in the editor; to try it, build the game and publish the build folder. Unity 2021.3 or later is required, with Mono or
IL2CPP. Mobile and console platforms are not supported.

## Node.js and Electron

Add `node/dalga.js` and the library to your program. You don't need an npm package or a build step.

```js
const dalga = require('./dalga');

dalga.baslat('my-app', 'https://updates.example.com', 'PUBLIC_KEY');
if (dalga.bildirim()) show(SHARING_NOTICE);

// "Update now" button (in plain Node.js, call process.exit() instead)
if (dalga.hazir() && dalga.yenidenBaslat()) app.quit();
```

In Electron, call Dalga from the main process. The library can't be loaded from inside an `.asar` archive, so add
`"extraResources": ["dalga.dll"]` to your electron-builder configuration. Updates are off while you develop with `electron .`.
Electron hasn't been tested yet.

## C and C++

```c
#include <stdio.h>
#include "dalga.h"

int main(void) {
    dalga_baslat("my-app", "https://updates.example.com", "PUBLIC_KEY", NULL);
    if (dalga_bildirim()) puts(SHARING_NOTICE);
    /* ... your program ... */
    dalga_kapat();
    return 0;
}
```

The last argument of `dalga_baslat` is the program's folder; with `NULL`, Dalga uses the folder of the running program. To build:

```
cl program.c dalga.dll.lib                                          Visual C++
gcc program.c -L. -ldalga -Wl,-rpath,'$ORIGIN' -o program           Linux
cc program.c -L. -ldalga -Wl,-rpath,@executable_path -o program     macOS
```

Call `dalga_kapat` yourself when the program closes. For an *Update now* button, call `dalga_yeniden_baslat()` and close the program
if it returns 1. All text is UTF-8.

## Rust

You don't need a separate file; the updater is compiled into your program.

```toml
[dependencies]
dalga = { git = "https://github.com/lofnyy/dalga", tag = "v0.2.0" }
```

```rust
fn main() {
    if let Err(why) = dalga::baslat("my-app", "https://updates.example.com", "PUBLIC_KEY", None) {
        eprintln!("updates are off: {why}");
    }
    if dalga::bildirim().is_some() { println!("{SHARING_NOTICE}"); }
    // ... your program ...
    dalga::kapat();
}
```

## Other languages

Any language that can call C functions (Go, Java, Delphi, Lua and so on) can use the library directly; the functions are declared in
[`dalga.h`](../entegrasyon/c/dalga.h). If your program runs through an interpreter on Windows, use `dalga_yeniden_acma_komutu` to set
the command that reopens it; the Python file does this for you. If you write a binding, please [contribute](../CONTRIBUTING.md) it.

## Functions

| What it does | C | Python | C# | Node.js | Rust |
|---|---|---|---|---|---|
| Start the updater | `dalga_baslat` | `baslat` | `Baslat` | `baslat` | `baslat` |
| Get the sharing notice | `dalga_bildirim` | `bildirim` | `Bildirim` | `bildirim` | `bildirim` |
| Turn sharing on or off | `dalga_paylasim` | `paylasim` | `Paylasim` | `paylasim` | `paylasim` |
| Set the upload limit (KiB/s) | `dalga_yukleme_siniri` | `yukleme_siniri` | `YuklemeSiniri` | `yuklemeSiniri` | `yukleme_siniri` |
| Get the status | `dalga_durum` | `durum` | `DurumJson` | `durum` | `durum` |
| Is an update ready to install? | `dalga_hazir` | `hazir` | `Hazir` | `hazir` | `hazir` |
| Install and reopen the program | `dalga_yeniden_baslat` | `yeniden_baslat` | `YenidenBaslat` | `yenidenBaslat` | `yeniden_baslat` |
| The program is closing | `dalga_kapat` | automatic | automatic | automatic | `kapat` |

The upload limit is 1024 KiB/s by default; 0 means no limit.

## Status fields

| Field | Meaning |
|---|---|
| `durum` | The current state; see the table below |
| `surum` | Installed version |
| `yeni_surum`, `notlar`, `acil` | Incoming version, its release notes, and whether it is urgent |
| `inen`, `toplam` | Bytes downloaded so far and in total, for a progress bar |
| `sunucudan`, `kullanicilardan`, `gonderilen` | Bytes received from the server, received from other users, and sent to other users |
| `bagli` | Number of users connected right now |
| `paylasim` | Whether sharing is on |
| `bildirim` | If not empty, the sharing notice has yet to be shown to the user |
| `hata` | If something went wrong, the reason (in Turkish) |

| `durum` | State |
|---|---|
| `kapali` | Updates are off |
| `kontrol` | Checking for updates |
| `guncel` | Up to date |
| `bekliyor` | Waiting for its turn to download |
| `iniyor` | Downloading |
| `hazir` | Ready; installed when the program closes |
| `hata` | Something went wrong |
