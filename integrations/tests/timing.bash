#!/usr/bin/env bash
# Locally exercise the real PS0/prompt loop without starting an SSH session.
set -eu
export HISTFILE=/dev/null TERM=dumb INPUTRC=/dev/null
export FT_BASH="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)/forgeterm.bash"
unset PROMPT_COMMAND BASH_ENV ENV PS0
if (( BASH_VERSINFO[0] < 5 )); then
    echo 'SKIP Bash < 5 lacks EPOCHREALTIME'
    exit 0
fi
for FT_MODE in --conpty-cwd --osc7; do
    export FT_MODE
    trace=$("$BASH" --noprofile --norc -i 2>&1 <<'SHELL'
PS1=
PS0='<before>'
if [[ $FT_MODE == --osc7 ]] && (( BASH_VERSINFO[0] > 5 || BASH_VERSINFO[1] > 0 )); then PROMPT_COMMAND=([0]='printf "<original=%s>" "$?"' [2]=':'); else PROMPT_COMMAND='printf "<original=%s>" "$?"; # comment'; fi
source "$FT_BASH" "$FT_MODE" --timing
source "$FT_BASH" "$FT_MODE" --timing
builtin command -p sleep 0.12; (exit 37)
printf '<after=%s>\n' "$?"
false | true
exit 0
SHELL
    )
    if [[ $FT_MODE == --osc7 ]]; then
        prefix=$'\033]777;ForgeTerm-Result;v1;'
    else
        prefix=$'\033]2;ForgeTerm-Cwd;v2;'
    fi
    [[ $trace == *'<original=37>'*'<after=37>'* ]] || { echo 'Bash status lost'; exit 1; }
    [[ $trace != *'<before><before>'* && $trace == *'<before>'* ]] || exit 1
    body=${trace#*"$prefix"37;}
    [[ $trace != "$body" && $body != *"$prefix"37\;* && $body == *"$prefix"0\;* ]] || exit 1
    ms=${body%%;*}
    [[ $ms =~ ^[0-9]+$ ]] && (( ms >= 100 )) || exit 1
    echo "PASS $FT_MODE elapsed_ms=$ms status=37 original_status=true duplicate=false"
done
