#!/usr/bin/env bash
# Spider-Man 2 map-screen repro (#479): launch the game, Continue the last save, open the map,
# and take a GPU readback probe. Run on the device desktop (KDE Wayland; the game runs under
# XWayland) with the glasses in Full-SBS. Keys go through xdotool to the game's X window:
# a desktop tool that types through uinput (ydotool) does not reach the game.
#
# Full key list for tests: docs/spiderman2/test-keys.md.
# Key sequence it sends (do the same by hand with a keyboard):
#   1. Main menu ("CONTINUE GAME", Continue highlighted): Return   -> loads the last save
#   2. In gameplay (about 60 s of loading):                Tab      -> opens the map
#      (M and Escape do not open the map)
#   3. Optional: F8 toggles force-2D / auto (same as gamepad Back+LB)
#   4. Probe: touch "$state/probe.trigger" (or press F9); BMPs land next to the log
#
# Usage: tools/sm2-map-repro.sh [--no-launch] [--no-probe]
set -euo pipefail

state="${XDG_STATE_HOME:-$HOME/.local/state}/flat3d"
log="$state/sm2vr-sbs.log"
launch=1
probe=1
for arg in "$@"; do
    case "$arg" in
        --no-launch) launch=0 ;;
        --no-probe) probe=0 ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done
export DISPLAY="${DISPLAY:-:0}"

press() { # press <key> [hold seconds]
    local win
    win="$(xdotool search --name "Marvel's Spider-Man 2" | head -n1)"
    [ -n "$win" ] || { echo "game window not found" >&2; return 1; }
    xdotool windowactivate --sync "$win"
    xdotool keydown "$1"
    sleep "${2:-0.2}"
    xdotool keyup "$1"
}

wait_for() { # wait_for <seconds> <command...>
    local t="$1"; shift
    for _ in $(seq "$t"); do "$@" && return 0; sleep 1; done
    return 1
}

glasses_ok() { # the glasses sleep or drop out of SBS between runs: need an output at 3840x1080
    kscreen-doctor -o 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' | grep -q "Geometry: .* 3840x1080"
}
check_glasses() {
    glasses_ok && return 0
    echo "glasses are not at 3840x1080 (asleep or not in SBS): wake them, switch to SBS, rerun" >&2
    exit 3
}

check_glasses
if [ "$launch" = 1 ]; then
    mkdir -p "$state/old"
    [ -f "$log" ] && mv "$log" "$state/old/sm2vr-sbs.$(date +%s).log"
    xdg-open steam://rungameid/2651280 >/dev/null 2>&1 &
    echo "waiting for the game window..."
    wait_for 600 xdotool search --name "Marvel's Spider-Man 2" >/dev/null
    echo "waiting for the main menu (first composited frame + 30 s)..."
    wait_for 300 grep -q "compositor: first" "$log"
    sleep 30
    echo "main menu: Return (Continue)"
    press Return
    echo "loading the save (75 s)..."
    sleep 75
fi

check_glasses
geo="$(xdotool search --name "Marvel's Spider-Man 2" | head -n1 | xargs xdotool getwindowgeometry)"
echo "$geo"
echo "$geo" | grep -q "Position: 0,0" || echo "warning: game window is not on the glasses (expected Position: 0,0)" >&2
echo "gameplay: Tab (map)"
press Tab 0.3
sleep 4

if [ "$probe" = 1 ]; then
    touch "$state/probe.trigger"
    wait_for 30 test ! -e "$state/probe.trigger"
    sleep 5
    grep "probe #" "$log" | tail -n 9
fi
grep "early window spoof hooks" "$log" || true
