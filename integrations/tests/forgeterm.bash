#!/usr/bin/env bash
# Run with bash --noprofile --norc integrations/tests/forgeterm.bash
set -eu
export HISTFILE=/dev/null TERM=dumb
unset PROMPT_COMMAND CDPATH BASH_ENV ENV
integration=$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)/forgeterm.bash
work=$(mktemp -d "${TMPDIR:-/tmp}/forgeterm-hook.XXXXXXXX")
dir="$work/中文 % #;\$~+_-.!"
cleanup() {
    if [[ -L $work/link ]]; then
        unlink -- "$work/link"
    fi
    rmdir -- "$dir" "$work"
}
trap cleanup EXIT
mkdir -- "$dir"
export integration dir
# A non-interactive shell (including SCP or SFTP helpers) must stay silent.
source "$integration"
if declare -F __forgeterm_prompt >/dev/null || [[ -n ${PROMPT_COMMAND-} ]]; then
    exit 1
fi
fail() { printf 'FAIL %s\n' "$*" >&2; exit 1; }

# Run an actual interactive read/evaluate/prompt loop with a private history.
# The hook should preserve prior code, including comments and non-zero status.
trace=$("$BASH" --noprofile --norc -i 2>&1 <<'BASH_INPUT'
PS1=
PROMPT_COMMAND='printf "<prior=%s>" "$?"; # trailing comment'
source "$integration"
source "$integration"
cd -P -- "$dir"
(exit 27)
exit 0
BASH_INPUT
) || fail 'interactive shell'
prefix=$'\033]7;file://localhost/'
suffix='/%E4%B8%AD%E6%96%87%20%25%20%23%3B%24~%2B_-.%21'$'\a'
[[ $trace == *"$prefix"*"$suffix"* ]] || fail 'UTF-8 or reserved byte encoding'
[[ $trace == *"<prior=27>$prefix"* ]] || fail 'original command status'
count=0
while [[ $trace == *"$suffix"* ]]; do
    trace=${trace#*"$suffix"}
    ((count += 1))
done
[[ $count == 2 ]] || fail "expected one hook per changed-directory prompt, saw $count"

# Check sparse arrays, the explicit title fallback and switching back to OSC 7.
trace=$("$BASH" --noprofile --norc -i -c '
    set -u
    cd -P -- "$dir" || exit 10
    unset PROMPT_COMMAND
    source "$integration" || exit 17
    [[ $PROMPT_COMMAND == __forgeterm_prompt ]] || exit 18
    unset PROMPT_COMMAND
    PROMPT_COMMAND=([0]=":" [2]="true")
    source "$integration" --conpty || exit 11
    source "$integration" --conpty || exit 12
    if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
        [[ ${PROMPT_COMMAND[0]} == : && ${PROMPT_COMMAND[2]} == true &&
            ${#PROMPT_COMMAND[@]} == 3 && ${PROMPT_COMMAND[3]} == __forgeterm_prompt ]] || exit 13
    else
        [[ ${PROMPT_COMMAND[2]} == true && ${#PROMPT_COMMAND[@]} == 2 ]] || exit 14
    fi
    (exit 23)
    __forgeterm_prompt
    [[ $? == 23 ]] || exit 15
    source "$integration" --osc7 || exit 16
    __forgeterm_prompt
' 2>&1) || fail 'array / transport / exit code'
title=$'\033]2;ForgeTerm-Cwd;file://localhost/'
[[ $trace == *"$title"*"$suffix$prefix"*"$suffix"* ]] || fail 'transport change'

# A logical path can cross a symlink. Report the physical directory.
if [[ $(uname -s) != MINGW* && $(uname -s) != MSYS* ]] && ln -s -- "$dir" "$work/link"; then
    trace=$("$BASH" --noprofile --norc -i -c '
        cd -L -- "$1" || exit 1
        source "$integration"
        __forgeterm_prompt
    ' bash "$work/link" 2>&1) || fail 'symbolic link'
    [[ $trace == *"$prefix"*"$suffix"* ]] || fail 'physical path'
    printf 'PASS physical symlink path\n'
else
    printf 'SKIP symbolic links on this filesystem\n'
fi
printf 'PASS Bash hook: real prompts, idempotence, UTF-8, status, string/array, OSC 7, opt-in title\n'
