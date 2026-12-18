# Witty shell integration for bash (4.4 or newer).
#
# Witty loads this file automatically (bash --rcfile). To load it yourself
# instead, add this line to ~/.bashrc:
#
#   [ -n "${WITTY_SHELL_INTEGRATION_DIR-}" ] && source "$WITTY_SHELL_INTEGRATION_DIR/bash/witty.bash"
#
# It reports each prompt, command line, command start and exit status to Witty
# (OSC 133/633 marks carrying the terminal's nonce) and the current folder
# (OSC 7). It prints nothing else and leaves your prompt and $? alone.

# Take the nonce out of the environment before anything else runs, so
# nothing the startup files start (exec tmux, keychain) inherits it.
if [[ -n "${WITTY_SHELL_INTEGRATION_NONCE-}" ]]; then
    __witty_nonce=$WITTY_SHELL_INTEGRATION_NONCE
    builtin export -n __witty_nonce # even under `set -a`
    builtin unset WITTY_SHELL_INTEGRATION_NONCE
fi

# Injected through --rcfile: read the startup files bash would have read
# (bash already ran its system bashrc, if it has one). Kept at top level so
# `declare` in those files stays global.
if [[ -n "${WITTY_BASH_INJECT-}" ]]; then
    builtin unset WITTY_BASH_INJECT
    # A copy of this file sourced from those files waits for this one.
    __witty_injecting=1
    if [[ -n "${WITTY_BASH_LOGIN-}" ]]; then
        builtin unset WITTY_BASH_LOGIN
        [[ -r /etc/profile ]] && builtin source /etc/profile
        if [[ -r ~/.bash_profile ]]; then
            builtin source ~/.bash_profile
        elif [[ -r ~/.bash_login ]]; then
            builtin source ~/.bash_login
        elif [[ -r ~/.profile ]]; then
            builtin source ~/.profile
        fi
    else
        [[ -r ~/.bashrc ]] && builtin source ~/.bashrc
    fi
    builtin unset __witty_injecting
elif [[ -n "${__witty_injecting-}" ]]; then
    builtin return 0
fi

[[ $- == *i* && -n "${__witty_nonce-}" ]] || builtin return 0
# Loaded already.
[[ -n "${__witty_loaded-}" ]] && builtin return 0
((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4))) || builtin return 0

__witty_loaded=1
__witty_running=0 # 1 between a command's C mark and its D mark
__witty_armed=    # set once the prompt is drawn; the next command is the user's
__witty_histno=   # the newest history number once PROMPT_COMMAND has run
__witty_line=

# Sets __witty_line to the newest history entry and __witty_histno to its
# number (both empty when history is empty or off).
__witty_last_history() {
    __witty_line=$(HISTTIMEFORMAT='' builtin history 1)
    if [[ $__witty_line =~ ^\ *([0-9]+)[\ *]\ (.*)$ ]]; then
        __witty_histno=${BASH_REMATCH[1]}
        __witty_line=${BASH_REMATCH[2]}
    else
        __witty_histno=
        __witty_line=
    fi
}

# OSC 7 with $PWD percent-encoded, byte by byte.
__witty_osc7() {
    builtin local LC_ALL=C p="$PWD" out='' c i
    if [[ $p == *[!A-Za-z0-9/._~-]* ]]; then
        for ((i = 0; i < ${#p}; i++)); do
            c=${p:i:1}
            case $c in
            [A-Za-z0-9/._~-]) out+=$c ;;
            *) builtin printf -v c '%%%02X' "'$c" && out+=$c ;;
            esac
        done
    else
        out=$p
    fi
    builtin printf '\e]7;file://%s%s\e\\' "${HOSTNAME-}" "$out"
}

# Runs before each prompt; $? is the last command's status, and is returned
# so hooks after this one see it too (callers guard it from `set -e`).
__witty_precmd() {
    builtin local s="$?"
    if [[ $__witty_running == 1 ]]; then
        builtin printf '\e]133;D;%s;witty=%s\e\\' "$s" "$__witty_nonce"
        __witty_running=0
    fi
    __witty_osc7
    builtin printf '\e]133;A;witty=%s\e\\' "$__witty_nonce"
    builtin return "$s"
}

# Whether the line just read, which left the history number unchanged, is
# the newest history entry again: ignoredups skipped it, or erasedups
# dropped its older copy. $BASH_COMMAND (the line's first simple command)
# must be the whole entry or end where a separator follows. Never when
# anything else may have kept the line out, since a kept-out line leaves
# the number unchanged too and nothing a DEBUG trap can read tells it from
# a repeat: ignorespace or ignoreboth, HISTIGNORE, or history off.
__witty_repeated() {
    builtin local sep=$'^[[:blank:]]*($|[;&|\n])'
    builtin local hc=":${HISTCONTROL-}:"
    [[ -o history && -z ${HISTIGNORE-} ]] &&
        [[ $hc == *:ignoredups:* || $hc == *:ignoreboth:* || $hc == *:erasedups:* ]] &&
        [[ $hc != *:ignorespace:* && $hc != *:ignoreboth:* ]] &&
        [[ -n $BASH_COMMAND && $__witty_line == "$BASH_COMMAND"* ]] &&
        [[ ${__witty_line:${#BASH_COMMAND}} =~ $sep ]]
}

# Runs once a command line is read, before it runs. The command text comes
# from history, only if the line was added to it (HISTCONTROL may skip it)
# or repeats the newest entry.
__witty_preexec() {
    builtin local LC_ALL=C prev="$__witty_histno" line hex
    __witty_last_history
    if [[ -n $__witty_histno ]] && { [[ $__witty_histno != "$prev" ]] || __witty_repeated; }; then
        line=${__witty_line//\\/\\\\}
        line=${line//;/\\x3b}
        while [[ $line =~ [[:cntrl:]] ]]; do
            builtin printf -v hex '\\x%02x' "'${BASH_REMATCH[0]}"
            line=${line//"${BASH_REMATCH[0]}"/$hex}
        done
        builtin printf '\e]633;E;%s;%s\e\\' "$line" "$__witty_nonce"
    fi
    builtin printf '\e]133;C;witty=%s\e\\' "$__witty_nonce"
    __witty_running=1
}

if [[ -n "${bash_preexec_imported-}${__bp_imported-}" ]]; then
    # bash-preexec sets $? for each precmd function itself, so these
    # return 0 even when the last command failed (`set -e`).
    __witty_bp_precmd() { __witty_precmd || builtin :; }
    precmd_functions=(__witty_bp_precmd "${precmd_functions[@]}")
    preexec_functions+=(__witty_preexec)

    # bash-preexec runs precmd before the user's PROMPT_COMMAND, which
    # may import history. Take the baseline after that import, but before
    # the framework arms DEBUG for the next typed command. In 0.6 and 0.7
    # this is the delayed installer, or its final hook if already installed.
    __witty_tail=${__bp_install_string-}
    if [[ ${PROMPT_COMMAND[*]-} == *__bp_interactive_mode ]]; then
        __witty_tail=__bp_interactive_mode
    fi
    if [[ -n $__witty_tail && ${PROMPT_COMMAND[*]-} == "$__witty_tail" ]]; then
        # Only the installer. No user prompt command follows precmd.
        precmd_functions+=(__witty_last_history)
    elif [[ -n $__witty_tail && ${PROMPT_COMMAND[*]-} == "${PROMPT_COMMAND-}" &&
            ${PROMPT_COMMAND-} == *$'\n'"$__witty_tail" ]]; then
        PROMPT_COMMAND=${PROMPT_COMMAND%"$__witty_tail"}$'__witty_last_history\n'"$__witty_tail"
    elif [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
        if [[ -n $__witty_tail && ${PROMPT_COMMAND[-1]-} == "$__witty_tail" ]]; then
            PROMPT_COMMAND[-1]=__witty_last_history
            PROMPT_COMMAND+=("$__witty_tail")
        else
            PROMPT_COMMAND+=(__witty_last_history)
        fi
    else
        PROMPT_COMMAND+=$'\n__witty_last_history'
    fi
    builtin unset __witty_tail
else
    # The last thing PROMPT_COMMAND runs, so nothing may follow it there.
    # The history baseline is taken here, after the user's PROMPT_COMMAND
    # (`history -n` may read other sessions' lines), and from now on the
    # first command the DEBUG trap sees is the user's. Returns $? untouched,
    # except under `set -e`, where a failure would end the shell (bash
    # restores $? for the prompt after PROMPT_COMMAND either way).
    __witty_arm() {
        builtin local s="$?"
        __witty_last_history
        __witty_armed=1
        [[ $- == *e* ]] && builtin return 0
        builtin return "$s"
    }

    # The DEBUG trap; $1 is the caller's $_, so `$_` survives the call.
    # Returns $? untouched for a trap chained after it. Commands run by a
    # `bind -x` key binding (READLINE_POINT is set only then) and by
    # completion are not the user's command line.
    __witty_debug() {
        builtin local s="$?"
        # `extdebug` and `set -T` make functions inherit the trap, so it also
        # fires inside this script's own prompt functions: not the user's.
        [[ ${FUNCNAME[1]-} == __witty_* ]] && builtin return "$s"
        if [[ -n $__witty_armed && -z "${COMP_LINE-}" && -z "${READLINE_POINT+x}" ]]; then
            __witty_armed=
            # An empty line: PROMPT_COMMAND runs again, no command ran.
            [[ $BASH_COMMAND == __witty_precmd* ]] || __witty_preexec
        fi
        builtin return "$s"
    }

    # Elsewhere a non-zero status is passed on only as the left side of
    # `&&`, where it cannot trip the user's `set -e`.
    __witty_trap=$(builtin trap -p DEBUG)
    __witty_trap=${__witty_trap#"trap -- '"}
    __witty_trap=${__witty_trap%"' DEBUG"}
    __witty_trap=${__witty_trap//"'\\''"/"'"}
    if [[ -n $__witty_trap ]]; then
        builtin trap -- "__witty_debug \"\$_\" && builtin : \"\$_\"; $__witty_trap" DEBUG
    else
        # The trap must succeed: extdebug skips a command whose DEBUG trap
        # fails. `:` keeps $_.
        builtin trap -- '__witty_debug "$_" || builtin : "$_"' DEBUG
    fi
    builtin unset __witty_trap

    if [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
        PROMPT_COMMAND=('__witty_precmd && builtin :' "${PROMPT_COMMAND[@]}" __witty_arm)
    else
        PROMPT_COMMAND=$'__witty_precmd && builtin :\n'"${PROMPT_COMMAND-}"$'\n__witty_arm'
    fi
fi
