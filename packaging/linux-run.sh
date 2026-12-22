#!/usr/bin/env bash
# Developer launcher for an existing Linux build. No packages or settings change.
set -eu

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
bin="${CARGO_TARGET_DIR:-$root/target}/debug/forgeterm"
if [[ ! -x $bin ]]; then
    printf 'Missing %s\nRun cargo build --locked --offline -p forgeterm from the repository root.\n' "$bin" >&2
    exit 1
fi

# Some WSLg compositors expose xdg_wm_base v1. GPUI 0.2.2 requires v2.
# Match the actual WSLg socket so nested or native Wayland stays untouched.
socket=${WAYLAND_DISPLAY:-}
if [[ -n $socket && $socket != /* && -n ${XDG_RUNTIME_DIR:-} ]]; then
    socket=$XDG_RUNTIME_DIR/$socket
fi
if [[ -n ${DISPLAY:-} && -S $socket && $socket -ef /mnt/wslg/runtime-dir/wayland-0 ]]; then
    unset WAYLAND_DISPLAY
fi
exec "$bin" "$@"
