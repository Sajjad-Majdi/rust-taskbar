#!/usr/bin/env bash
# Screenshots of the bar, quick panel and menus, drawn offscreen by RustTaskbar.exe --shot, each run on a new
# hidden desktop through `rtb run-hidden` (no window is made; nothing shows on the screen). Real data, read-only.
# Usage: tools/shots.sh OUT_DIR [debug|release] [r13|r14|r15|r16|r17]   (r13: the round-13 Settings and Quick Settings shots;
# r14: upright islands at the screen's sides, the magnifier near a screen end)
# Side files (result text, step log) and the shot data folder go to %TEMP%\rtb-shot-data; nothing is deleted.
set -u
OUT="$1"
PROFILE="${2:-debug}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/$PROFILE"
SIDE="${TEMP:-/tmp}/rtb-shot-data"
mkdir -p "$OUT" "$SIDE"
OUTW="$(cygpath -w "$OUT")"
EXE="$(cygpath -w "$BIN/RustTaskbar.exe")"
DATA="$(cygpath -w "$SIDE")"
shot() {
  local name="$1"; shift
  "$BIN/rtb.exe" run-hidden 90 "$EXE" --shot "$OUTW\\$name.png" --data "$DATA" "$@" > /dev/null
  echo "$name: $(cat "$OUT/$name.png.txt" 2>/dev/null)"
  mv -f "$OUT/$name.png.txt" "$OUT/$name.png.log" "$SIDE/" 2>/dev/null
}
if [ "${3:-}" = "r17" ]; then
  # Reserve space: the strip is the app's own last rows going on, blurred (a photo viewer, a dark editor, a light
  # document); the dark pages that share the surface colours
  shot r17-max-reserve-photo-dark --dark --set "max=1,maxmode=1,maxapp=1"
  shot r17-max-reserve-editor-dark --dark --set "max=1,maxmode=1,maxapp=2"
  shot r17-max-reserve-document-light --light --set "max=1,maxmode=1,maxapp=0"
  shot r17-quick-dark --dark --panel quick
  shot r17-calendar-dark --dark --panel calendar
  exit 0
fi
if [ "${3:-}" = "r16" ]; then
  # Settings' one choice for maximized apps; Reserve space (the strip filled with a blur of the app's colours) and
  # Full screen; the full-width bar; the tray's hidden icons above their own button; the calendar at the wall
  shot r16-settings-layout-dark --dark --panel settings --set "sec=1"
  shot r16-settings-layout-full-width-light --light --panel settings --set "sec=1,full=1"
  shot r16-max-reserve-space-dark --dark --set "max=1,maxmode=1"
  shot r16-max-reserve-space-full-width-light --light --set "full=1,max=1,maxmode=1"
  shot r16-max-full-screen-dark --dark --set "max=1,maxmode=0"
  shot r16-full-width-dark --dark --set "full=1"
  shot r16-tray-overflow-dark --dark --panel tray
  shot r16-tray-overflow-light --light --panel tray
  shot r16-calendar-dark --dark --panel calendar
  shot r16-quick-light --light --panel quick
  exit 0
fi
if [ "${3:-}" = "r15" ]; then
  # the calendar
  # lined up with the status island at the right wall; the full-width bar
  shot r15-calendar-bottom-right-dark --dark --panel calendar
  shot r15-quick-bottom-right-light --light --panel quick
  shot r15-full-width-dark --dark --set "full=1"
  shot r15-full-width-calendar-light --light --panel calendar --set "full=1"
  exit 0
fi
if [ "${3:-}" = "r14" ]; then
  # islands dragged to the screen's sides stand upright; the magnifier near a screen end
  shot r14-left-apps-right-status-dark --dark --set "isl1=left:0.5,isl2=right:0.5"
  shot r14-left-apps-right-status-light --light --set "isl1=left:0.5,isl2=right:0.5"
  shot r14-left-apps-mag-top-dark --dark --set "isl1=left:0.0,magy=150"
  shot r14-right-apps-mag-light --light --set "isl1=right:0.5,magy=540"
  shot r14-bottom-left-apps-mag-dark --dark --set "isl1=bottom:0.0,magx=120"
  shot r14-top-apps-mag-light --light --set "isl1=top:0.5,magx=960"
  shot r14-all-left-dark --dark --set "isl0=left:0.15,isl1=left:0.5,isl2=left:0.9"
  shot r14-quick-from-right-light --light --panel quick --set "isl2=right:0.5"
  shot r14-calendar-from-right-dark --dark --panel calendar --set "isl2=right:0.5"
  exit 0
fi
if [ "${3:-}" = "r13" ]; then
  for i in 0 1 2 3; do shot "r13-settings-sec$i-dark" --dark --panel settings --set "sec=$i"; done
  shot r13-settings-sec2-moved-light --light --panel settings --set "sec=2,moved=1"
  shot r13-quick-vpn-dark --dark --panel quick --set "vpn=1"
  shot r13-quick-vpn-page1-light --light --panel quick --set "vpn=2"
  exit 0
fi
shot v3-01-bar-workspaces-dark --dark --workspaces "Main,AIVA,Thesis"
shot v3-02-bar-workspaces-light --light --workspaces "Main,AIVA,Thesis" --ws-cur 1
shot v3-03-right-click-menu-dark --dark --panel menu
shot v3-04-right-click-menu-light --light --panel menu
shot v3-05-window-preview-dark --dark --panel preview
shot v3-06-settings-dark --dark --panel settings
shot v3-07-settings-light --light --panel settings
shot v3-08-workspace-menu-dark --dark --panel wsmenu --workspaces "Main,AIVA,Thesis"
shot v3-10-quick-panel-light-150pct --light --scale 1.5 --panel quick
