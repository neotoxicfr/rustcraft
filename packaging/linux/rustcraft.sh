#!/bin/sh
# Rustcraft Linux launcher script: to be chosen as the "Java executable" of the 26.3 installation in the
# official launcher. It puts Rustcraft's data in lasting folders (otherwise it would go to /tmp and
# worlds would be lost on reboot), then starts the game with the same arguments.
HERE=$(dirname "$(readlink -f "$0")")
DATA=${XDG_DATA_HOME:-$HOME/.local/share}/rustcraft
export RUSTCRAFT_GAME_DIR=${RUSTCRAFT_GAME_DIR:-$DATA}
export RUSTCRAFT_CACHE=${RUSTCRAFT_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/rustcraft}
export RUSTCRAFT_MC_DIR=${RUSTCRAFT_MC_DIR:-$HOME/.minecraft}
# The game itself finds the Java that prepares the data (once): RUSTCRAFT_JAVA if set, otherwise the
# runtime this version asks for in the launcher's folder, otherwise JAVA_HOME. No other version's runtime
# is tried: an older one cannot run this version.
mkdir -p "$RUSTCRAFT_GAME_DIR" "$RUSTCRAFT_CACHE" || exit
exec "$HERE/rustcraft" "$@"
