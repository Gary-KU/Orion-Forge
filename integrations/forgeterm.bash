# Source this file explicitly in the remote interactive Bash session.
# Nothing is installed or written to disk. Both ConPTY modes use the title.
if [[ $- != *i* ]]; then
    return 0 2>/dev/null || exit 0
fi

# Both protocols use the same byte encoding. The caller owns local 'encoded'.
__forgeterm_encode() {
    local LC_ALL=C path=$1 byte escape i
    encoded=
    [[ $path == /* && ${#path} -le 1024 ]] || return 1
    if [[ $path != *[!a-zA-Z0-9._~/-]* ]]; then
        encoded=$path
    else
        for ((i = 0; i < ${#path}; i++)); do
            byte=${path:i:1}
            case $byte in
                [a-zA-Z0-9._~/-]) encoded+=$byte ;;
                *)
                    builtin printf -v escape '%%%02X' "'$byte"
                    encoded+=$escape
                    ;;
            esac
        done
    fi
}

__forgeterm_prompt() {
    local status=$? LC_ALL=C path
    local uri=file://localhost encoded= mode=7
    local completed= start=${__ft_start-} now=${EPOCHREALTIME-} elapsed
    __ft_start=
    if [[ $start && $start != *[!0-9]* && ${#start} -le 18 ]]; then
        now=${now//[!0-9]/}
        if [[ $now && ${#now} -le 18 ]]; then
            elapsed=$(( (10#$now - 10#$start) / 1000 ))
            if (( elapsed >= 0 && elapsed <= 2592000000 )); then
                completed="$status;$elapsed;$start"
            fi
        fi
    fi
    # ConPTY may merge adjacent titles. Leave the open request in place
    # through the next prompt instead of immediately replacing it with Cwd.
    # Keep the final newline of pwd distinct from any newline in the path.
    if path=$(builtin pwd -P 2>/dev/null && builtin printf .); then
        __forgeterm_encode "${path%$'\n.'}" || encoded=
    fi
    # ConPTY may merge adjacent titles. Leave the open request in place
    # through the next prompt, but still report the physical directory via
    # OSC 7 so a user's OSC 7 PROMPT_COMMAND cannot replace it with a logical
    # symlink path after ft.
    if [[ ${__forgeterm_open_title-} == 1 ]]; then
        __forgeterm_open_title=
        if [[ $encoded ]]; then
            builtin printf '\033]7;file://localhost%s\007' "$encoded" >&2
        fi
        return "$status"
    fi

    # A URI with no path invalidates the previous hint on failure or overflow.
    if [[ ${__forgeterm_transport-} == title* ]]; then
        mode='2;ForgeTerm-Cwd'
        if [[ $completed && $encoded ]] && (( ${#encoded} + ${#uri} + ${#completed} + 18 <= 960 )); then
            mode+=";v2;$completed"
        fi
        if (( ${#encoded} + ${#uri} + 14 > 960 )); then
            encoded=
        fi
    fi
    builtin printf '\033]%s;%s%s\007' "$mode" "$uri" "$encoded" >&2
    if [[ $mode == 7 && $completed ]]; then
        builtin printf '\033]777;ForgeTerm-Result;v1;%s\007' "$completed" >&2
    fi
    return "$status"
}

__forgeterm_position() {
    # Check decimal text only. Never put a user-supplied value in (( ... )).
    [[ -n $1 && $1 != 0* && $1 != *[!0-9]* &&
        ( ${#1} -lt 10 || ( ${#1} -eq 10 && $1 < 2147483648 ) ) ]]
}

function ft() {
    local LC_ALL=C target=. kind=P line=0 col=0 path encoded= mode=777 header
    (( $# <= 1 )) || return 2
    if (( $# == 1 )); then
        target=$1
        [[ -n $target && ${#target} -le 4096 ]] || return 2
        # Literal names win, including names ending in one or two numbers.
        # Check again after removing just one suffix (e.g. 'file:2' + ':5').
        if [[ ! -e $target && ! -L $target && $target == *:* ]]; then
            line=${target##*:}
            target=${target%:*}
            if [[ ! -e $target && ! -L $target && $target == *:* ]]; then
                col=$line
                __forgeterm_position "$col" || return 2
                line=${target##*:}
                target=${target%:*}
            fi
            __forgeterm_position "$line" || return 2
        fi
        if [[ -d $target ]]; then
            [[ $line == 0 ]] || return 2
            kind=D
        elif [[ -f $target ]]; then
            kind=F
        else
            return 1
        fi
    fi

    # cd in a subshell, bypass CDPATH and never change the interactive cwd.
    # Only a final file symlink needs an external resolver. Use the system
    # search path, not an executable supplied by the current project.
    [[ $target == /* ]] || target=./$target
    if [[ $kind == F && -L $target ]]; then
        path=$(builtin command -p realpath -e -- "$target" 2>/dev/null && builtin printf .) || return 1
        path=${path%$'\n.'}
    else
        local parent=$target
        if [[ $kind == F ]]; then
            parent=${target%/*}
        fi
        path=$(builtin cd -P -- "${parent:-/}" >/dev/null 2>&1 &&
            builtin pwd -P 2>/dev/null && builtin printf .) || return 1
        path=${path%$'\n.'}
        if [[ $kind == F ]]; then
            path=${path%/}/${target##*/}
        fi
    fi
    [[ $path != *[[:cntrl:]]* && $path != *\\* ]] || return 2
    __forgeterm_encode "$path" || return 2
    header="ForgeTerm-Open;v1;$kind;$line;$col;"
    if [[ ${__forgeterm_transport-} == title* ]]; then
        (( ${#header} + ${#encoded} <= 960 )) || return 2
        if [[ $__forgeterm_transport == titlecwd ]]; then
            # PS1 may replace the last Cwd title. Bundle pwd and the target
            # when they fit, preserving v1 for long paths.
            local here saved=$encoded
            here=$(builtin pwd -P 2>/dev/null && builtin printf .) || return 1
            here=${here%$'\n.'}
            [[ $here != *[[:cntrl:]]* && $here != *\\* ]] || return 2
            if __forgeterm_encode "$here" &&
                (( ${#header} + ${#encoded} + 3 + ${#saved} <= 960 )); then
                # ConPTY can suppress an unchanged title on repeated ft.
                if [[ ${__forgeterm_open_bit-} == 1 ]]; then
                    __forgeterm_open_bit=0
                else
                    __forgeterm_open_bit=1
                fi
                header="ForgeTerm-Open;v2;$kind;$line;$col;$__forgeterm_open_bit;$encoded;"
            fi
            encoded=$saved
        fi
        mode=2
    fi
    builtin printf '\033]%s;%s%s\007' "$mode" "$header" "$encoded" >&2 || return 1
    if [[ $mode == 2 ]]; then
        __forgeterm_open_title=1
    fi
}

__forgeterm_attach() {
    local decl flags entry
    decl=$(builtin declare -p PROMPT_COMMAND 2>/dev/null) || decl=
    flags=${decl#declare }
    flags=${flags%% *}
    # Do not mutate another variable through a nameref, or export a function
    # invocation to child shells that have not sourced this integration.
    if [[ $flags == *[rnAilux]* ]]; then
        builtin printf '%s\n' 'ForgeTerm: unsupported PROMPT_COMMAND attributes' >&2
        return 1
    fi
    case ${1-} in
        --conpty-cwd) __forgeterm_transport=titlecwd ;;
        --conpty) __forgeterm_transport=title ;;
        *) __forgeterm_transport=osc7 ;;
    esac
    __forgeterm_open_title=
    # PS0 is expanded in the parent after a complete line is read, before
    # execution. The empty slice captures time without tracing the command.
    local timed=
    if [[ ${2-} == --timing && ${EPOCHREALTIME-} ]] && builtin shopt -q promptvars; then
        local clock='${__ft_empty:0:$((__ft_start=10#0${EPOCHREALTIME//[!0-9]/},0))}'
        __ft_empty= __ft_start=
        if [[ ${PS0-} != *"$clock"* ]]; then
            PS0=$clock${PS0-}
        fi
        timed=1
    fi
    # Ubuntu's PS1 can overwrite the only title ConPTY forwards. Remove
    # only an initial, invisible title. Never touch visible prompt text.
    if [[ $__forgeterm_transport == title* ]]; then
        local p=${PS1-} end='\]'
        local first=${p%%"$end"*}
        case $first in
            '\[\e]'[02]';'*'\a'|'\[\033]'[02]';'*'\007')
                [[ $p == "$first$end"* ]] && PS1=${p#"$first$end"} ;;
        esac
    fi
    if [[ $flags == *a* ]] && (( BASH_VERSINFO[0] > 5 ||
            (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
        for entry in "${PROMPT_COMMAND[@]}"; do
            [[ $entry == __forgeterm_prompt ]] && return 0
        done
        if [[ $timed ]]; then
            PROMPT_COMMAND=(__forgeterm_prompt "${PROMPT_COMMAND[@]}")
        else
            PROMPT_COMMAND+=(__forgeterm_prompt)
        fi
    else
        # Older Bash reads only index zero. A newline preserves trailing
        # comments and avoids adding a second semicolon to the old command.
        case $'\n'${PROMPT_COMMAND-}$'\n' in
            *$'\n__forgeterm_prompt\n'*) return 0 ;;
        esac
        if [[ $timed ]]; then
            PROMPT_COMMAND=__forgeterm_prompt${PROMPT_COMMAND:+$'\n'$PROMPT_COMMAND}
        else
            PROMPT_COMMAND=${PROMPT_COMMAND:+$PROMPT_COMMAND$'\n'}__forgeterm_prompt
        fi
    fi
}
__forgeterm_attach "${1-}" "${2-}"
