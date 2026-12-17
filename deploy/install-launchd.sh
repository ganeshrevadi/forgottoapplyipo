#!/usr/bin/env bash
# Install (or reinstall) the daily launchd job on macOS.
# Usage: deploy/install-launchd.sh /absolute/path/to/forgottoapplyipo
set -euo pipefail

LABEL="com.forgottoapplyipo"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
LOG_DIR="$HOME/Library/Logs"
BIN="${1:-$(command -v forgottoapplyipo || true)}"

if [[ -z "$BIN" || ! -x "$BIN" ]]; then
  echo "Usage: $0 /absolute/path/to/forgottoapplyipo" >&2
  exit 1
fi
case "$BIN" in
  /*) ;;
  *) BIN="$(cd "$(dirname "$BIN")" && pwd)/$(basename "$BIN")" ;;
esac

mkdir -p "$HOME/Library/LaunchAgents" "$LOG_DIR"
sed -e "s|__BIN__|$BIN|g" -e "s|__LOG_DIR__|$LOG_DIR|g" \
  "$SCRIPT_DIR/$LABEL.plist" > "$PLIST"

launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
launchctl bootstrap "gui/$(id -u)" "$PLIST"

echo "Installed $PLIST"
echo "  binary : $BIN"
echo "  runs   : daily at 10:30 local time (edit $PLIST to change)"
echo "  logs   : $LOG_DIR/forgottoapplyipo.log"
echo
echo "Make sure your settings live in $HOME/.config/forgottoapplyipo/.env"
echo "To uninstall: launchctl bootout gui/$(id -u)/$LABEL && rm $PLIST"
