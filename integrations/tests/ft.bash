#!/usr/bin/env bash
# Run from a clean shell. Use a real interactive shell, without a PTY or SSH.
set -eu
export HISTFILE=/dev/null TERM=dumb
unset PROMPT_COMMAND CDPATH BASH_ENV ENV
integration=$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)/forgeterm.bash
fail() { printf 'FAIL %s\n' "$*" >&2; exit 1; }
if [[ $- != *i* ]]; then
    source "$integration"
    if declare -F ft >/dev/null; then fail 'noninteractive ft'; fi
    exec "$BASH" --noprofile --norc -i -c 'source "$1"' bash "${integration%/*}/tests/ft.bash"
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/forgeterm-ft.XXXXXXXX")
special='中文 #%;.c'
literal='$(touch OWNED).c'
files=('main.c' '-file' "$special" "$literal" 'subdir/driver.c')
printf -v wide '%060d' 0
wide=${wide//0/中}
cleanup() {
    builtin cd -P -- "$work" || return
    local f
    for f in "${files[@]}" OWNED; do
        if [[ -f $f || -L $f ]]; then unlink -- "$f"; fi
    done
    if [[ -d $wide/$wide ]]; then rmdir -- "$wide/$wide"; fi
    if [[ -d $wide ]]; then rmdir -- "$wide"; fi
    rmdir -- subdir
    builtin cd -P -- .. && rmdir -- "$work"
}
builtin cd -P -- "$work"
mkdir -- subdir
trap cleanup EXIT
for file in "${files[@]}"; do : >"$file"; done

source "$integration" --osc7
source "$integration" --osc7
[[ $PROMPT_COMMAND == __forgeterm_prompt ]] || fail 'duplicate hook'
__forgeterm_encode "$PWD"
base=$encoded
op=$'\033]777;ForgeTerm-Open;v1;'
title=$'\033]2;ForgeTerm-Open;v1;'
end=$'\a'
expect() {
    local payload=$1 actual
    shift
    actual=$(ft "$@" 2>&1 && printf .) || fail "ft rejected $*"
    [[ $actual == "$op$payload$end." ]] || fail "unexpected packet for $*"
    [[ ! -e OWNED ]] || fail 'filename was executed'
}
reject() {
    local actual
    if actual=$(ft "$@" 2>&1); then fail "ft unexpectedly accepted $*"; fi
    [[ -z $actual ]] || fail 'invalid request wrote output'
}
CDPATH=/invalid
expect "P;0;0;$base"
expect "D;0;0;$base" .
expect "D;0;0;$base/subdir" ./subdir
expect "F;0;0;$base/main.c" subdir/../main.c
expect "F;0;0;$base/-file" -file
expect "F;120;0;$base/main.c" main.c:120
expect "F;120;5;$base/main.c" "$PWD/main.c:120:5"
expect "F;2147483647;1;$base/subdir/driver.c" subdir/driver.c:2147483647:1
expect "F;1;2;$base/%E4%B8%AD%E6%96%87%20%23%25%3B.c" "$special:1:2"
expect "F;0;0;$base/%24%28touch%20OWNED%29.c" "$literal"
reject ""
reject main.c subdir
printf -v long '%01024d' 0
if __forgeterm_encode "/$long"; then fail 'oversized physical path'; fi
for input in missing.c subdir:2 main.c:0 main.c:-1 main.c:2:0 main.c:2147483648 \
    main.c:999999999999999999999999 main.c:1:2:3 'main.c:$(touch OWNED)' ; do
    reject "$input"
done
[[ ! -e OWNED ]] || fail 'invalid position was executed'
original=$PWD
ft subdir/driver.c 2>/dev/null
[[ $PWD == "$original" && $PROMPT_COMMAND == __forgeterm_prompt ]] || fail 'shell state'
out=$(ft main.c 2>/dev/null)
[[ -z $out ]] || fail 'unexpected stdout'
printf 'PASS ft: file, position, folder, focus, UTF-8, quoting, invalid input, shell isolation\n'

if [[ $(uname -s) != MINGW* && $(uname -s) != MSYS* ]]; then
    files+=('real:2' 'real:2:3' 'name:tag' $'bad\n' 'bad\name')
    for file in "${files[@]:5}"; do : >"$file"; done
    expect "F;0;0;$base/real%3A2" real:2
    expect "F;0;0;$base/real%3A2%3A3" real:2:3
    expect "F;7;0;$base/real%3A2" real:2:7
    expect "F;7;3;$base/name%3Atag" name:tag:7:3
    reject $'bad\n'
    reject 'bad\name'
    printf 'PASS ft: literal colons and unsafe names\n'
    if ln -s -- subdir/driver.c link.c; then
        files+=(link.c)
        expect "F;9;0;$base/subdir/driver.c" link.c:9
        printf 'PASS ft: final symlink\n'
    fi
else
    printf 'SKIP POSIX-only filenames and symlinks on MSYS\n'
fi

source "$integration" --conpty
source "$integration" --conpty
# The raw path fits in 1024 bytes but its percent-encoded title exceeds 960.
mkdir -- "$wide" "$wide/$wide"
reject "$wide/$wide"
trace=$( { ft main.c:120:5 && __forgeterm_prompt && __forgeterm_prompt; } 2>&1) ||
    fail 'ConPTY command'
cwd=$'\033]2;ForgeTerm-Cwd;file://localhost'
osc7=$'\033]7;file://localhost'
[[ $trace == "${title}F;120;5;$base/main.c$end${osc7}$base$end$cwd$base$end" ]] || fail 'ConPTY title ordering'
source "$integration" --conpty-cwd
source "$integration" --conpty-cwd
[[ $PROMPT_COMMAND == __forgeterm_prompt ]] || fail 'duplicate v2 hook'
__forgeterm_open_bit=0
v2=$'\033]2;ForgeTerm-Open;v2;'
trace=$( { ft subdir/ && __forgeterm_prompt && __forgeterm_prompt; } 2>&1) ||
    fail 'ConPTY v2 directory'
[[ $trace == "${v2}D;0;0;1;$base;$base/subdir$end${osc7}$base$end$cwd$base$end" ]] || fail 'ConPTY bundled pwd'
trace=$(ft "$special:120:5" 2>&1) || fail 'ConPTY v2 encoded filename'
[[ $trace == "${v2}F;120;5;1;$base;$base/%E4%B8%AD%E6%96%87%20%23%25%3B.c$end" ]] ||
    fail 'ConPTY v2 position'
trace=$(builtin cd -P -- ./subdir && ft ../main.c 2>&1) || fail 'ConPTY v2 independent paths'
[[ $trace == "${v2}F;0;0;1;$base/subdir;$base/main.c$end" ]] || fail 'ConPTY v2 physical pwd'
trace=$( { ft main.c:4:5 && ft main.c:4:5 && ft main.c:4:5; } 2>&1) || fail 'repeated ft'
one="${v2}F;4;5;1;$base;$base/main.c$end"
zero="${v2}F;4;5;0;$base;$base/main.c$end"
[[ $trace == "$one$zero$one" ]] || fail 'repeated ft needs distinct titles'
__forgeterm_encode "$PWD/$wide"
trace=$(builtin cd -P -- "./$wide" && ft . 2>&1) || fail 'long path fallback'
[[ $trace == "${title}D;0;0;$encoded$end" ]] || fail 'v2 exceeds title budget'
reject "$wide/$wide"
source "$integration" --conpty
[[ $(ft . 2>&1) == "${title}D;0;0;$base$end" ]] || fail 'legacy title transport not restored'
printf 'PASS ft: bundled ConPTY cwd, distinct repeated titles, independent paths, position, v1 length fallback\n'
source "$integration" --osc7
expect "F;0;0;$base/main.c" main.c
printf 'PASS ft: ConPTY open survives next prompt, cwd resumes, OSC transport restored\n'
