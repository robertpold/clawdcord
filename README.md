<p align="center">
  <img src=".github/icon.png" width="128" alt="">
</p>

<h3 align="center">clawdcord</h3>

<p align="center">Shows what Claude is doing in your Discord status.</p>

<p align="center">
  <img src=".github/card.png" width="360" alt="Discord card: Claude Code, Thinking, 8 active sessions">
</p>

## Install

Works with the Claude app for Mac and with Claude Code in the terminal. You need macOS 14 or later, Swift 6 and the Discord desktop app.

1. Create an application in the [Discord Developer Portal](https://discord.com/developers/applications) and copy its Application ID. The name doesn't matter.
2. Run the installer with that ID:

   ```sh
   git clone https://github.com/robertpold/clawdcord.git
   cd clawdcord
   ./install.sh <application-id>
   ```

3. If Discord already shows Claude as a game, remove it in Settings > Registered Games.

## Configure

Settings live in `config.json`. Each state gets its text and image in `statuses`, and `sites` adds a link button when you work in a given folder. Images must be public URLs. Run `./install.sh` again to apply changes, or `./install.sh remove` to uninstall.

clawdcord reads Claude's session logs on your Mac and talks only to the Discord app. Discord gets the status text, the model name and the counts. Paths, code and messages stay on your Mac.

## License

[MIT](LICENSE)
