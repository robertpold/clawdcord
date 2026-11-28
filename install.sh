#!/bin/bash
set -euo pipefail

LABEL="local.clawdcord"
ROOT="$(cd "$(dirname "$0")" && pwd)"
CONFIG="$ROOT/config.json"
EXAMPLE="$ROOT/config.example.json"
BIN="$ROOT/bin/clawdcord"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
LOG="$HOME/Library/Logs/clawdcord.log"
DOMAIN="gui/$(id -u)"
BOOTSTRAP_ATTEMPTS=5

usage() {
  echo "usage: $0 [DISCORD_APPLICATION_ID] | $0 remove" >&2
  exit 64
}

xml() {
  printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'
}

unload() {
  launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true
}

if [ "${1:-}" = "remove" ]; then
  unload
  rm -f "$PLIST"
  echo "removed"
  exit 0
fi
[ $# -le 1 ] || usage

[ -f "$CONFIG" ] || cp "$EXAMPLE" "$CONFIG"
if [ $# -eq 1 ]; then
  [[ "$1" =~ ^[0-9]{17,20}$ ]] || { echo "Discord Application ID is 17-20 digits" >&2; exit 65; }
  sed -i '' -E "s/\"clientId\": *\"[^\"]*\"/\"clientId\": \"$1\"/" "$CONFIG"
fi
grep -Eq '"clientId": *"[0-9]{17,20}"' "$CONFIG" || { echo "set the Discord Application ID: $0 <ID>" >&2; exit 65; }

swift build -c release --package-path "$ROOT"
mkdir -p "$(dirname "$BIN")" "$(dirname "$PLIST")" "$(dirname "$LOG")"
install -m 755 "$(swift build -c release --package-path "$ROOT" --show-bin-path)/clawdcord" "$BIN"

SOCKETS=""
while IFS= read -r socket; do
  SOCKETS+="<key>$(xml "$socket")</key><true/>"
done < <("$BIN" --discord-sockets)
[ -n "$SOCKETS" ] || { echo "cannot find the Discord socket folder" >&2; exit 1; }

cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$(xml "$BIN")</string>
    <string>$(xml "$CONFIG")</string>
  </array>
  <key>KeepAlive</key><dict><key>PathState</key><dict>$SOCKETS</dict></dict>
  <key>ThrottleInterval</key><integer>30</integer>
  <key>ProcessType</key><string>Background</string>
  <key>Nice</key><integer>10</integer>
  <key>LowPriorityIO</key><true/>
  <key>StandardErrorPath</key><string>$(xml "$LOG")</string>
</dict>
</plist>
EOF
plutil -lint -s "$PLIST"

unload
for attempt in $(seq "$BOOTSTRAP_ATTEMPTS"); do
  launchctl bootstrap "$DOMAIN" "$PLIST" 2>/dev/null && break
  [ "$attempt" -lt "$BOOTSTRAP_ATTEMPTS" ] || { echo "launchctl bootstrap failed" >&2; exit 1; }
  sleep 1
done
echo "installed, log: $LOG"
