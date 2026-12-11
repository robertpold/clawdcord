<p align="center">
  <img src=".github/icon.png" width="128" alt="">
</p>

<h3 align="center">clawdcord</h3>

<p align="center">Shows what Claude is doing in your Discord status.</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/card-dark.png">
    <img src=".github/card.png" width="480" alt="Discord card going through Thinking, Reading code, Searching the web, Writing code, Running commands, Waiting for a reply and Idle">
  </picture>
</p>

<p align="center"><a href="https://github.com/robertpold/clawdcord/releases/latest"><b>Download for Windows</b></a> · <a href="#macos">Install on macOS</a></p>

clawdcord is a small background app for Windows and macOS. It watches the session logs Claude keeps on your computer and updates your Discord card every time Claude switches from reading to writing code, running commands or waiting for you. It works with the Claude desktop app and with Claude Code in the terminal.

It stays out of the way: about 1 MB of memory on Windows and 8 MB on a Mac, and no work at all while Discord is closed.

## Statuses

<div align="center">
<table>
  <tr>
    <td align="center"><img src=".github/status-typing.png" width="140" alt=""></td>
    <td align="center"><img src=".github/status-building.png" width="140" alt=""></td>
    <td align="center"><img src=".github/status-waiting.png" width="140" alt=""></td>
    <td align="center"><img src=".github/status-sleeping.png" width="140" alt=""></td>
  </tr>
  <tr>
    <td align="center"><b>Thinking</b><br><sub>Reading code<br>Searching the web<br>Using the browser<br>Directing agents</sub></td>
    <td align="center"><b>Writing code</b><br><sub>Running commands<br>Working</sub></td>
    <td align="center"><b>Waiting for a reply</b><br><sub>Claude is done,<br>your turn</sub></td>
    <td align="center"><b>Idle</b><br><sub>Nothing for 10 minutes,<br>hidden after 30</sub></td>
  </tr>
</table>
</div>

The second line changes every 6 seconds between the model, the number of active sessions, the tokens used today and the site you're working on. The timer counts from when you started working and starts over after a 20 minute break. When you're idle, it shows how long ago Claude last did something.

## Install

First create an application in the [Discord Developer Portal](https://discord.com/developers/applications) and copy its Application ID. The name doesn't matter. If Discord already shows Claude as a game, remove it in Settings > Registered Games.

### Windows

You need Windows 10 or 11 and the Discord desktop app.

1. Download `clawdcord-windows-x64.zip` from the [latest release](https://github.com/robertpold/clawdcord/releases/latest) and unzip it.
2. Open `clawdcord.exe` and paste your Application ID. Or run it from a terminal in that folder:

   ```bat
   clawdcord.exe install <application-id>
   ```

The app moves to `%LOCALAPPDATA%\clawdcord`, starts with Windows and runs quietly in the background. If Windows warns about an unknown publisher, click More info, then Run anyway. To check the download first, see [Verify a download](#verify-a-download). Run `clawdcord.exe status` from either folder to see whether it runs and what it did last.

### macOS

You need macOS 14 or later, Swift 6 and the Discord desktop app.

```sh
git clone https://github.com/robertpold/clawdcord.git
cd clawdcord
./install.sh <application-id>
```

The installer builds the app, sets it to run whenever Discord is open and prints where the log is.

## Site buttons

Tell clawdcord which folder belongs to which site, and the card gets a button with your link while Claude works there:

```json
"sites": [
  { "path": "~/Developer/my-site", "label": "example.com", "url": "https://example.com" }
]
```

Links in `buttons` show up all the time. Discord allows two buttons per card and doesn't show them on your own profile, so ask a friend to check.

## Configure

Everything lives in `config.json`: next to the installer on a Mac, in `%LOCALAPPDATA%\clawdcord` on Windows. `statuses` sets the text and picture for each state, `tools` decides which state a tool counts as, and `texts` holds the title and the wording of the second line, so you can translate the card.

```json
"statuses": {
  "code": { "text": "Writing code", "image": "https://example.com/building.gif" }
},
"tools": {
  "Edit": "code",
  "Bash": "run"
}
```

Pictures must be public URLs because Discord loads them itself. To apply changes, run `./install.sh` again on a Mac, or `clawdcord.exe stop` and then `clawdcord.exe start` on Windows.

## Privacy and security

clawdcord has no network code. It never goes online and talks only to the Discord app on your computer, through the local socket Discord opens for this. Discord gets the status text, the model name, the counts and your site links. Paths, code and messages stay on your computer.

It needs no admin rights and keeps no passwords or tokens. The Application ID in `config.json` is public by design: it only tells Discord which card to show.

| | Windows | macOS |
| --- | --- | --- |
| Reads | Claude's session logs in `%USERPROFILE%\.claude\projects` and the process list, to see whether `claude.exe` runs | Claude's session logs in `~/.claude/projects` and whether the Claude app is open |
| Writes | `%LOCALAPPDATA%\clawdcord`: the two exe files, `config.json`, its log and the `state` folder | the build in the cloned folder, `~/Library/Application Support/clawdcord`, `~/Library/Logs/clawdcord.log` and `~/Library/LaunchAgents/local.clawdcord.plist` |
| Starts | from the `clawdcord` value in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | from that launch agent, while Discord is open |
| Connects to | `\\.\pipe\discord-ipc-0` to `discord-ipc-9` | `discord-ipc-0` to `discord-ipc-9` in your user temp folder |

The Windows app uses four Rust libraries: `serde` and `serde_json` to read JSON, `memchr` to find line breaks and `windows-sys` for the Windows API. The Mac app uses none.

### Verify a download

Since 2.0.1, GitHub Actions builds and tests every Windows release from its tagged commit with [this workflow](.github/workflows/windows.yml). Next to the zip you'll find `SHA256SUMS` and `clawdcord-windows-x64.cdx.json`, a CycloneDX list of every library inside. GitHub also signs a record that ties each file, and each exe in the zip, to that commit.

```sh
sha256sum -c SHA256SUMS
gh attestation verify clawdcord-windows-x64.zip --repo robertpold/clawdcord
```

In PowerShell, `Get-FileHash clawdcord-windows-x64.zip` prints the hash to compare with `SHA256SUMS`. The Mac app builds from source on your computer, so you can read every line it runs.

## Uninstall

On Windows:

```bat
%LOCALAPPDATA%\clawdcord\clawdcord.exe remove
```

On a Mac:

```sh
./install.sh remove
```

This stops it and removes the launch agent. To leave nothing behind, also delete the cloned folder, `~/Library/Application Support/clawdcord` and `~/Library/Logs/clawdcord.log`.

## License

[MIT](LICENSE)
