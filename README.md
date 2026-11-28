# clawdcord

Shows what Claude is doing in your Discord status. Works with the Claude app for Mac, including its Code tab, and with Claude Code in the terminal.

<img src=".github/card.png" width="268" alt="Discord card: Claude Code, Thinking, 8 active sessions">

The first line says what Claude is busy with right now: thinking, writing code, running commands, reading files, searching the web, using the browser, running agents or waiting for you. Each state has its own animated Clawd. The second line rotates through the model, the number of active sessions and the tokens used today. The timer shows how long you have been working without a break.

## Install

You need macOS 14 or later, Swift 6 (Xcode or the Command Line Tools) and the Discord desktop app.

1. Create an application in the [Discord Developer Portal](https://discord.com/developers/applications) and copy its Application ID. The name doesn't matter, because the card title comes from `texts.title` in the config.
2. Clone the repo and run the installer with that ID:

   ```sh
   git clone https://github.com/robertpold/clawdcord.git
   cd clawdcord
   ./install.sh <application-id>
   ```

   It creates `config.json`, builds the binary and registers a launch agent.
3. If Discord already detects Claude as a game, remove it in Settings > Registered Games. Otherwise you will see two cards.

Run `./install.sh` again after you edit `config.json`. To uninstall, run `./install.sh remove`.

## Configure

| Key | Meaning |
| --- | --- |
| `clientId` | Discord Application ID |
| `rotateSeconds` | How often the second line changes, 5 or more |
| `activeMinutes` | A session counts as active if it wrote to its log within this many minutes |
| `streakGapMinutes` | A break this long restarts the timer |
| `hideAfterMinutes` | Once Claude is closed, hide the card after this many quiet minutes |
| `claudeBundleId` | Bundle ID of the Claude app |
| `projectsDir` | Where the session logs are |
| `stateDir` | Where counters are kept between restarts |
| `sites` | Project folders that get a label and a link button on the card |
| `buttons` | Buttons that are always shown, each with a `label` of up to 32 characters and a `url`. Discord shows two at most, and a site button comes first |
| `statuses` | Text and image for each state |
| `tools` | Which Claude tool maps to which state. A trailing `*` matches a prefix |
| `defaultTool` | State for tools that are not in `tools` |
| `texts` | Card title, language (`en` or `ru`), plural forms, and short forms for thousands, millions and billions where `{n}` is the number |

## How it works

clawdcord is a small Swift program with no dependencies. launchd starts it in the background at low priority when Discord opens its local socket. When Discord quits, it saves its counters and exits.

It reads only the new lines of the session logs in `~/.claude/projects` and wakes up on file system events instead of polling. It uses no Claude tokens and makes no network requests. The only thing it talks to is Discord on the same Mac.

## Privacy

Discord gets the status texts, the model name, the session and token counts, and the labels and links from `sites` and `buttons`. Paths, folder and file names, code and messages never leave your Mac. A folder that isn't listed in `sites` is never shown. Your settings live in `config.json`, which git ignores.

## Files

- Log: `~/Library/Logs/clawdcord.log`
- Counters: `~/Library/Application Support/clawdcord`
- Launch agent: `~/Library/LaunchAgents/local.clawdcord.plist`

To log every card change, run it by hand with `CLAWDCORD_DEBUG=1 bin/clawdcord config.json`. Tests run with `swift test`.

## Credits

The default animations come from [claude-rpc](https://github.com/rar-file/claude-rpc) and load from its CDN. Point `statuses` at your own images if you prefer.

## License

[MIT](LICENSE)
