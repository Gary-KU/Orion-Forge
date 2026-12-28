#!/bin/sh
# Fixed sh -c program. Arguments are a build digest and a fixed operation.
# Keep LF and no single quotes. No user/project strings in the SSH command.
set -efu
umask 077
export LC_ALL=C
hash=$1
mode=$2
case $hash in *[!0-9a-f]*) exit 1 ;; esac
[ "${#hash}" = 64 ] || exit 1
base=./.local/share/forgeterm
bin=$base/agents
target=$bin/$hash
stage=$bin/.install-$hash
new=$stage/new
staging=0
frame() {
    printf "Content-Length: %s\r\n\r\n%s" "${#1}" "$1"
}
fail() {
    if [ "$staging" = 1 ]; then cleanup || :; fi
    if [ "$mode" = probe ]; then frame "error $1"; fi
    exit 1
}
absent() {
    [ ! -L "$1" ] && [ ! -e "$1" ]
}
# Existing users keep their original agent, including SSH accounts without
# GNU coreutils. A corrupt installed sidecar never falls through to the old one.
case $mode in
    --save-stdio)
        export FORGETERM_SAVE_DETAIL=1
        if absent "$target"; then exec ./.local/bin/forge-remote-agent "$mode"; fi ;;
    --index-stdio|--install-stdio|--stdio|--intel-stdio)
        if absent "$target"; then exec ./.local/bin/forge-remote-agent "$mode"; fi ;;
    probe) ;;
    *) exit 1 ;;
esac
uid=$(/usr/bin/id -u)
[ "$uid" -gt 0 ] && [ "$(/usr/bin/id -ru)" = "$uid" ] || fail account
case ${HOME-} in /*) ;; *) fail home ;; esac
case $HOME in /|*[![:print:]]*) fail home ;; esac
[ "$(/usr/bin/pwd -P)" = "$HOME" ] && [ . -ef "$HOME" ] || fail home
# Owned, searchable directories. Pre-existing user prefixes (HOME/.local/share)
# allow group-write/setgid common on shared build servers (0775/2755), while
# ForgeTerm-owned subdirectories stay private (0700).
user_dir() {
    [ ! -L "$1" ] && [ -d "$1" ] && [ -x "$1" ] || exit 1
    info=$(/usr/bin/stat -c %u:%a:%d:%i -- "$1") || exit 1
    case $info in
        "$uid":[1357][0-7][0145]:*|"$uid":[0123][1357][0-7][0145]:*) printf "%s" "$info" ;;
        *) exit 1 ;;
    esac
}
directory() {
    [ ! -L "$1" ] && [ -d "$1" ] && [ -x "$1" ] || exit 1
    info=$(/usr/bin/stat -c %u:%a:%d:%i -- "$1") || exit 1
    case $info in "$uid":[1357][0145][0145]:*) printf "%s" "$info" ;; *) exit 1 ;; esac
}
digest() {
    sum=$(/usr/bin/sha256sum < "$1") || exit 1
    printf "%s" "${sum%% *}"
}
# Only a positive, framed install request enters the creation path. Check
# each parent before descending, and pin the observed chain across consent.
snapshot() {
    binding=$(user_dir .) || fail unsafe
    for part in ./.local ./.local/share "$base" "$bin"; do
        if absent "$part"; then
            if [ "$1" = create ]; then
                /usr/bin/mkdir -m 700 -- "$part" || fail unsafe
            else
                binding="$binding|-"
                continue
            fi
        fi
        case $part in
            ./.local|./.local/share) current=$(user_dir "$part") || fail unsafe ;;
            *) current=$(directory "$part") || fail unsafe ;;
        esac
        binding="$binding|$current"
    done
}
snapshot read
if ! absent "$target"; then
    [ ! -L "$target" ] && [ -f "$target" ] || fail unsafe
    [ "$(/usr/bin/stat -c %u:%a:%h -- "$target")" = "$uid:700:1" ] || fail unsafe
    [ "$(/usr/bin/stat -c %s -- "$target")" -le 33554432 ] || fail unsafe
    [ "$(digest "$target")" = "$hash" ] || fail unsafe
    if [ "$mode" != probe ]; then exec "$target" "$mode"; fi
    old=$hash
else
    [ "$mode" = probe ] || exit 1
    old=-
fi
[ "$(/usr/bin/uname -s)" = Linux ] || fail platform
arch=$(/usr/bin/uname -m)
case $arch in x86_64|aarch64) ;; *) fail platform ;; esac
blocked=0
absent "$stage" || blocked=1
frame "$arch $uid $old $blocked $HOME"
[ "$arch" = x86_64 ] && [ "$blocked" = 0 ] && [ "$old" = - ] || exit 0
expected=$binding
cr=$(printf "\r")
IFS= read -r line && IFS= read -r blank && IFS= read -r request || exit 0
[ "$line" = "Content-Length: $((${#request}+1))$cr" ] && [ "$blank" = "$cr" ] || fail protocol
set -- $request
[ "$#" = 3 ] && [ "$1" = install ] && [ "$3" = "$hash" ] || fail protocol
size=$2
case $size in 0*|*[!0-9]*) fail protocol ;; esac
[ "$size" -ge 64 ] && [ "$size" -le 33554432 ] || fail protocol
snapshot read
[ "$binding" = "$expected" ] && absent "$target" && absent "$stage" || fail changed
snapshot create
expected=$binding
/usr/bin/mkdir -m 700 -- "$stage" || fail changed
lock=$(directory "$stage") || fail unsafe
locked() {
    [ "$(snapshot read; printf %s "$binding")" = "$expected" ] && [ "$(directory "$stage")" = "$lock" ]
}
cleanup() {
    trap - 0
    staging=0
    locked || return 1
    /usr/bin/rm -f -- "$new" && /usr/bin/rmdir -- "$stage"
}
staging=1
trap cleanup 0
trap "exit 1" HUP INT TERM PIPE
set -C
exec 3> "$new"
inode=$(/usr/bin/stat -c %d:%i "$new")
frame ready
received=0
while [ "$received" -lt "$size" ]; do
    n=$((size-received))
    if [ "$n" -gt 1048576 ]; then n=1048576; fi
    IFS= read -r line && IFS= read -r blank || exit 1
    [ "$line" = "Content-Length: $n$cr" ] && [ "$blank" = "$cr" ] || fail protocol
    /usr/bin/dd bs="$n" count=1 iflag=fullblock status=none >&3 || fail transfer
    received=$((received+n))
    [ "$(/usr/bin/stat -c %s "$new")" = "$received" ] || fail transfer
    if [ "$received" -lt "$size" ]; then frame "ack $received"; fi
done
exec 3>&-
locked && [ ! -L "$new" ] && [ -f "$new" ] || fail changed
[ "$(/usr/bin/stat -c %d:%i:%u:%h:%s "$new")" = "$inode:$uid:1:$size" ] || fail unsafe
[ "$(digest "$new")" = "$hash" ] || fail transfer
/usr/bin/chmod 700 "$new"
[ "$(/usr/bin/stat -c %d:%i:%u:%a:%h:%s "$new")" = "$inode:$uid:700:1:$size" ] || fail unsafe
locked && /usr/bin/ln -T -- "$new" "$target" || fail changed
cleanup || fail transfer
trap - HUP INT TERM PIPE
frame done
