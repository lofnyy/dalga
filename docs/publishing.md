# Publishing and hosting

Everything on this page is for you, the developer. Never give `swarmpatch-cli` or your secret key to your users.

## Commands

| Command | What it does |
|---|---|
| `swarmpatch-cli keygen` | Creates your signing key |
| `swarmpatch-cli publish` | Publishes a folder as a new version |
| `swarmpatch-cli serve` | Runs the update server |
| `swarmpatch-cli status` | Shows how far the latest version has spread |

`swarmpatch-cli help publish` lists every option of a command.

## Try it on your own computer

You can try everything without a server. Use `http://127.0.0.1:8787` as the server address in your program, then run:

```
swarmpatch-cli keygen
swarmpatch-cli publish ./build --app my-app --version 1.0.0
swarmpatch-cli serve
```

Copy the `build` folder to another place and start the program from there; that copy plays the part of your user's computer. Now
change something in your program and publish the same folder again with `--version 1.1.0`. The running copy downloads the new version
within a few seconds.

## Signing key

Run `swarmpatch-cli keygen` once. The public key goes into your program's code. The `swarmpatch.secret` file signs your versions:

- **Back it up.** If you lose it, you can't send another update to the programs that are already installed.
- **Keep it off your server.** Even if someone breaks into the server, they can't make your users install a forged version.

## Publishing a version

```
swarmpatch-cli publish ./build --app my-app --version 1.1.0 --notes "Bug fixes"
```

The folder is the one you give to your users. If your program runs straight from its source folder, publish a copy of that folder
instead of the original.

The command prepares the version in `data/releases` and adds a file called `swarmpatch.version` to the folder. **Include this file**
when you give the program to new users; it tells the program which version it is.

| Option | What it does |
|---|---|
| `--app`, `--version` | App name and version number |
| `--notes "..."` | Release notes that your program can display |
| `--critical` | Marks a critical version, such as a security fix: everyone can also download it from the server without waiting for their turn |
| `--keep settings.ini` | Protects a file that users change: if it already exists, it isn't overwritten. Can be used more than once. |
| `--key`, `--out` | Path of the secret key, and the folder that versions are written to |

Good to know:

- Use a separate app name for each operating system, for example `my-app-windows` and `my-app-linux`.
- Don't rename your program's executable between versions.
- `.git`, `__pycache__`, `.swarmpatch` and the folders that Unity marks as "do not ship" are left out automatically.
- Files that are no longer part of the new version are deleted from the user's computer. Files that you never published are not
  touched.

## Setting up a server

You need a computer that is always on and reachable from the internet; a small Linux server (VPS) is enough. The steps below assume
that `updates.example.com` points to your server.

**1. Copy the tool.** On the server, create a user called `swarmpatch` and a folder `/opt/swarmpatch` that belongs to it. Put
`linux-x64/swarmpatch-cli` in the folder and make it executable (`chmod +x`).

**2. Keep it running.** Create `/etc/systemd/system/swarmpatch.service`:

```ini
[Unit]
Description=SwarmPatch update server
Wants=network-online.target
After=network-online.target

[Service]
User=swarmpatch
WorkingDirectory=/opt/swarmpatch
ExecStart=/opt/swarmpatch/swarmpatch-cli serve
Restart=always
LimitNOFILE=100000

[Install]
WantedBy=multi-user.target
```

```
sudo systemctl enable --now swarmpatch
```

**3. Turn on HTTPS.** [Caddy](https://caddyserver.com) gets the certificate by itself. In `/etc/caddy/Caddyfile`:

```
updates.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

Behind a proxy such as Caddy, the update server can't see which internet address a user has. To connect to each other, the programs
then ask Cloudflare and Google for it. If you prefer your own STUN server, name it with `--stun`; without any, users can only
download from each other in the same local network.

**4. Upload your version.** Copy the chunks first and the manifests second, so that nobody sees a half-copied version. You don't need
to restart the server.

```
scp -r data/releases/my-app/chunks    swarmpatch@updates.example.com:/opt/swarmpatch/data/releases/my-app/
scp -r data/releases/my-app/manifests swarmpatch@updates.example.com:/opt/swarmpatch/data/releases/my-app/
```

Before the first upload, create the `data/releases/my-app` folder on the server.

**5. Watch it spread:**

```
$ swarmpatch-cli status my-app
release 2: 412 of 1280 users up to date, 655 online
1930.4 MB from the server, 21422.8 MB from users (92% saved)
```

`release 2` is the second version that you published. In this example, getting the update from other users saved 92% of the server's
traffic.

## Server options

| Option | Default | Meaning |
|---|---|---|
| `--listen` | `127.0.0.1:8787` | Address to listen on |
| `--data` | `data` | Folder for versions and records |
| `--first-wave` | `5` | Size of the first wave, as a percentage of the users who share |
| `--first-wave-min` | `3` | Smallest first wave, in users |
| `--sharing-weight` | `2` | Hours online that each shared GB counts for |
| `--slow-after` | `120` | Seconds until a user whose download from others is slow may use the server |
| `--max-rescues` | `50` | Users outside the first wave who may use the server at the same time |
| `--max-wait` | `1800` | Longest wait in seconds for a user who has nobody to download from |
| `--interval`, `--busy-interval` | `60`, `10` | Seconds between a program's reports to the server, when idle and while downloading |
| `--stun` | Cloudflare and Google | STUN servers that tell users their own internet address if the update server can't |
