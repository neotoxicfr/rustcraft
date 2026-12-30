#!/usr/bin/env bash
# Replays a scenario on the test server: starts the client with a per-tick trace, sends the
# file's RCON commands (one per line, "sleep N" to wait), closes the client, then prints the
# server's movement complaints and the trace summary. A failed replay prints neither.
#
#   tools/testmap/scenario.sh tools/testmap/scenarios/effects.txt [seconds of auto-walk]
set -e
SCEN="$1"
WALK="${2:-0}"
# Before the `cd`: a relative path starts from the caller's folder.
LINES_TO_SEND=$(grep -v '^\s*\(#\|$\)' "$SCEN") || { echo "no command read from '$SCEN'" >&2; exit 1; }
mapfile -t CMDS <<< "$LINES_TO_SEND"
T="$LOCALAPPDATA/rustcraft-re/$(python -I "$(dirname "$0")/../game_version.py")/server-test"
OUT="${TMPDIR:-/tmp}/rustcraft-scenario"
mkdir -p "$OUT"
rm -f "$OUT/trace.txt"  # never the trace of an earlier run
LOG="$T/console.log"
before=$(wc -l < "$LOG")
cd "$(dirname "$0")/../.."
env RUSTCRAFT_TRACE="$OUT/trace.txt" $([ "$WALK" != 0 ] && echo RUSTCRAFT_AUTOWALK=$WALK) \
    ./target/release/rustcraft.exe 127.0.0.1 25570 Rustcraft > "$OUT/client.log" 2>&1 &
CLIENT=$!
# This client only (another one may be open), also when the script stops early.
close_client() { kill -9 "$CLIENT" 2> /dev/null || true; }
trap close_client EXIT
sleep 8
REPLIES=$(python tools/testmap/rcon.py "$T" "${CMDS[@]}") || { echo "replay failed: no result" >&2; exit 1; }
close_client
trap - EXIT
wait "$CLIENT" 2> /dev/null || true  # closed: its trace no longer grows
grep -A1 '^> execute' <<< "$REPLIES" || true
echo "--- server ---"
tail -n +$((before + 1)) "$LOG" | grep -i "moved\|kick\|disconnect\|warn\|error" || echo "no complaints"
echo "--- trace ($OUT/trace.txt) ---"
python tools/testmap/trace.py "$OUT/trace.txt"
