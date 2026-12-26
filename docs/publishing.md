# Publishing and hosting

Everything on this page is for you, the developer. Never give `dalga-yayinci` or your secret key to your users.

## Commands

| Command | What it does |
|---|---|
| `dalga-yayinci anahtar` | Creates your signing key |
| `dalga-yayinci yayinla` | Publishes a folder as a new version |
| `dalga-yayinci sunucu` | Runs the update server |
| `dalga-yayinci durum` | Shows how far the latest version has spread |

## Try it on your own computer

You can try everything without a server. Use `http://127.0.0.1:8787` as the server address in your program, then run:

```
dalga-yayinci anahtar
dalga-yayinci yayinla ./build --uygulama my-app --surum 1.0.0
dalga-yayinci sunucu
```

Copy the `build` folder to another place and start the program from there; that copy plays the part of your user's computer. Now
change something in your program and publish the same folder again with `--surum 1.1.0`. The running copy downloads the new version
within a few seconds.

## Signing key

Run `dalga-yayinci anahtar` once. The public key goes into your program's code. The `dalga.secret` file signs your versions:

- **Back it up.** If you lose it, you can't send another update to the programs that are already installed.
- **Keep it off your server.** Even if someone breaks into the server, they can't make your users install a forged version.

## Publishing a version

```
dalga-yayinci yayinla ./build --uygulama my-app --surum 1.1.0 --notlar "Bug fixes"
```

The folder is the one you give to your users. If your program runs straight from its source folder, publish a copy of that folder
instead of the original.

The command prepares the version in `data/releases` and adds a file called `dalga.surum` to the folder. **Include this file** when
you give the program to new users; it tells the program which version it is.

| Option | What it does |
|---|---|
| `--uygulama`, `--surum` | App name and version number |
| `--notlar "..."` | Release notes that your program can display |
| `--acil` | Marks an urgent version, such as a security fix: everyone can also download it from the server without waiting for their turn |
| `--koru settings.ini` | Protects a file that users change: if it already exists, it isn't overwritten. Can be used more than once. |
| `--anahtar`, `--cikti` | Path of the secret key, and the folder that versions are written to |

Good to know:

- Use a separate app name for each operating system, for example `my-app-windows` and `my-app-linux`.
- Don't rename your program's executable between versions.
- `.git`, `__pycache__`, `.dalga` and the folders that Unity marks as "do not ship" are left out automatically.
- Files that are no longer part of the new version are deleted from the user's computer. Files that you never published are not
  touched.

## Setting up a server

You need a computer that is always on and reachable from the internet; a small Linux server (VPS) is enough. The steps below assume
that `updates.example.com` points to your server.

**1. Copy the tool.** On the server, create a user called `dalga` and a folder `/opt/dalga` that belongs to it. Put
`linux-x64/dalga-yayinci` in the folder and make it executable (`chmod +x`).

**2. Keep it running.** Create `/etc/systemd/system/dalga.service`:

```ini
[Unit]
Description=Dalga update server
Wants=network-online.target
After=network-online.target

[Service]
User=dalga
WorkingDirectory=/opt/dalga
ExecStart=/opt/dalga/dalga-yayinci sunucu
Restart=always
LimitNOFILE=100000

[Install]
WantedBy=multi-user.target
```

```
sudo systemctl enable --now dalga
```

**3. Turn on HTTPS.** [Caddy](https://caddyserver.com) gets the certificate by itself. In `/etc/caddy/Caddyfile`:

```
updates.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

**4. Upload your version.** Copy the chunks first and the manifests second, so that nobody sees a half-copied version. You don't need
to restart the server.

```
scp -r data/releases/my-app/chunks    dalga@updates.example.com:/opt/dalga/data/releases/my-app/
scp -r data/releases/my-app/manifests dalga@updates.example.com:/opt/dalga/data/releases/my-app/
```

Before the first upload, create the `data/releases/my-app` folder on the server.

**5. Watch it spread.** The tool's output is in Turkish:

```
$ dalga-yayinci durum my-app
sıra 2: 412/1280 kullanıcı güncel, 655 çevrimiçi
sunucudan 1930.4 MB, kullanıcılardan 21422.8 MB (%92 tasarruf)
```

In this example, 412 of 1,280 users have the second published version and 655 users are online. 1,930.4 MB came from the server and
21,422.8 MB from other users, which saved 92% of the server's traffic.

## Server options

| Option | Default | Meaning |
|---|---|---|
| `--dinle` | `127.0.0.1:8787` | Address to listen on |
| `--veri` | `data` | Folder for versions and records |
| `--ilk-yuzde` | `5` | Size of the first wave, as a percentage of the users who share |
| `--ilk-en-az` | `3` | Smallest first wave, in users |
| `--paylasim-agirligi` | `2` | Hours online that each shared GB counts for |
| `--yavas-bekleme` | `120` | Seconds until a user whose download from others is slow may use the server |
| `--en-cok-kurtarma` | `50` | Users outside the first wave who may use the server at the same time |
| `--en-cok-bekleme` | `1800` | Longest wait in seconds for a user who has nobody to download from |
| `--yoklama`, `--indirirken-yoklama` | `60`, `10` | Seconds between a program's reports to the server, when idle and while downloading |
| `--stun` | Cloudflare and Google | Servers that tell users their own internet address |
