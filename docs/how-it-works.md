# How it works

<img src="images/steps.svg" alt="1: the server sends the update to the first wave. 2: the first wave shares it. 3: everyone gets it from everyone else." width="100%">

## Who downloads from where?

Every running copy of your program exchanges short messages with the server, telling it which version it has and whether it is
sharing. When you publish a new version, running programs hear about it within seconds.

1. **The first wave.** Of the users who share, the 5 percent with the highest scores (at least 3 users) download the new version from
   the server. The score is the number of hours the program has been open, plus two hours for every GB shared. It halves every two
   weeks, so nobody stays ahead forever because of something they shared long ago.
2. **Spreading.** Everyone else gets chunks from the first wave and then from each other. Users who are still downloading already share
   the chunks they have.
3. **Nobody is left behind.** If nobody can connect to the first wave, the server picks the next users in line. It also opens to users
   whose download from others is slow or who can't connect to anyone. If you publish with `--critical`, everyone can download from the
   server right away.

You can change the percentage, the minimum number of users, the weight of sharing and the waiting times with the
[server options](publishing.md#server-options).

## Why are downloads small?

Files are split into chunks of 128 KB to 2 MB based on their content. Even if you insert data into the middle of a file, the chunks
after it stay the same, so only what really changed is downloaded. Chunks that are already on the user's disk are not downloaded
again.

## How do users find each other?

The program asks the update server which address it has on the internet. Behind a web proxy, the server can't see that address; the
program then asks the STUN servers of Cloudflare and Google. Two users who want to connect send each other small packets at the same
moment, which opens a path through their home routers; nobody has to set up port forwarding. Computers in the same home connect over
the local network, and their local addresses are not given to anyone outside.

Not every pair can connect. Many mobile networks and some company networks use a different port number for every connection, and most
home routers can't let such a user in. These users download from the server instead; there is no relay server.

## Why doesn't sharing clog the user's connection?

The sender constantly measures the delay that builds up on its connection. As the extra delay approaches 30 milliseconds, it slows
down; when the connection clears, it speeds up again. Uploads can therefore continue during a game or a video call. The speed is also
capped at 1024 KiB/s, which you can change with `set_upload_limit`.

In a simulated network, six users downloaded over a 40 Mbit/s connection at the same time, and the extra delay stayed at around 35
milliseconds ([`network.rs`](../crates/swarmpatch/tests/network.rs)).

## Trust

```
secret key (only you have it)
   └─ signature of the manifest (Ed25519)
        └─ SHA-256 of every file and every chunk
             └─ data written to disk
```

- The public key inside your program proves that the manifest, the list of files in a version, comes from you. Neither the server nor
  other users can change it.
- A chunk whose SHA-256 doesn't match the manifest is discarded, whether it came from a user or from the server. SwarmPatch
  disconnects from a user who sends corrupt data.
- Before an update is installed, every downloaded file is read back from disk and checked once more.
- The manifest of an older version is rejected if someone sends it again.

Data sent between users is not encrypted; it consists of the program files that you already give to everyone.

## Installation

The new version is prepared in the `.swarmpatch` folder while the program runs. The files are replaced when the program closes.

- **Windows** doesn't allow files that are in use to be overwritten. The library therefore runs a copy of itself with `rundll32.exe`,
  which is part of Windows. The copy waits for the program to close, replaces the files and, if asked to, reopens the program.
- On **Linux and macOS**, the program itself installs the update.

Every step is written to a journal. Even after a power cut, the next start finds either the complete old version or the complete new
one. The tests check this by interrupting an installation at every single step.

If an update has to overwrite a file that was changed by hand, the changed file is kept in `.swarmpatch/changed` (up to 64 MB per
file).

## Privacy

| Where? | What is stored? |
|---|---|
| On the user's computer | The `.swarmpatch` folder: a randomly generated ID, the sharing preference and the version being downloaded |
| On your server | A hash of the ID, its version, how long the program has been open, how many bytes it downloaded from which other ID, and its internet and local network addresses. Addresses are deleted one day after the last contact at the latest, user records after 90 days; the byte counts are kept. |
| With other users | Users who share or download can see the IP addresses of the users they connect to |
| With STUN servers | If the update server can't tell the program its internet address, for example behind a web proxy, the program sends a small request to Cloudflare and Google; with `--stun`, you can use your own server instead |

SwarmPatch doesn't collect names, e-mail addresses or usage data. Whoever distributes the program is responsible for showing the
sharing notice and for complying with local privacy law, such as the GDPR.

## Source code

| Folder | Contents |
|---|---|
| `crates/swarmpatch` | The library that programs embed: `net` (transport between users), `download`, `apply` (installation), `engine` (decisions), `capi` and `node` (interfaces for other languages) |
| `crates/cli` | `swarmpatch-cli`: publishing, the server and the selection of the first wave (`db`) |
| `crates/core` | What both have in common: the signed manifest, SHA-256 and messages |
| `bindings` | The files for each language |
| `e2e`, `tools` | Tests with real programs; scripts for building, packaging and releasing |
