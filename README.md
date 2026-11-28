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

clawdcord is a small background app for macOS. It watches the session logs Claude keeps on your Mac and updates your Discord card every time Claude switches from reading to writing code, running commands or waiting for you. It works with the Claude app for Mac and with Claude Code in the terminal, and it has no dependencies beyond Swift.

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

You need macOS 14 or later, Swift 6 and the Discord desktop app.

1. Create an application in the [Discord Developer Portal](https://discord.com/developers/applications) and copy its Application ID. The name doesn't matter.
2. Run the installer with that ID:

   ```sh
   git clone https://github.com/robertpold/clawdcord.git
   cd clawdcord
   ./install.sh <application-id>
   ```

3. If Discord already shows Claude as a game, remove it in Settings > Registered Games.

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

Everything lives in `config.json` next to the installer. `statuses` sets the text and picture for each state, `tools` decides which state a tool counts as, and `texts` holds the title and the wording of the second line, so you can translate the card.

```json
"statuses": {
  "code": { "text": "Writing code", "image": "https://example.com/building.gif" }
},
"tools": {
  "Edit": "code",
  "Bash": "run"
}
```

Pictures must be public URLs because Discord loads them itself. Run `./install.sh` again to apply changes.

## Privacy

clawdcord reads Claude's logs on your Mac and talks only to the Discord app. Discord gets the status text, the model name, the counts and your site links. Paths, code and messages stay on your Mac.

## Uninstall

```sh
./install.sh remove
```

## License

[MIT](LICENSE)
