# xlr8 shell integration for bash >= 3.2 (macOS's bash and Git Bash included).
#
# xlr8 starts bash with `--rcfile <this file> -i`, so this file runs instead
# of ~/.bashrc: it loads the user's own startup files first, then wraps
# PROMPT_COMMAND, PS1 and the DEBUG trap (keeping the user's) to emit:
#
#   OSC 133;A / 133;B      prompt start / input start (inside PS1)
#   OSC 633;E;<cmd>;<nonce> command text, before C
#   OSC 133;C              command output starts (DEBUG trap)
#   OSC 133;D;<exit>       command finished (PROMPT_COMMAND)
#   OSC 7;file://host/path current directory, at every prompt
#
# Nothing here forks a process on the prompt path: on Git Bash every fork
# costs tens of milliseconds. Output of builtins (`history 1`, `pwd -W`) is
# read back through a small per-shell file next to this script instead of a
# command substitution.
#
# To integrate by hand: source this file at the end of ~/.bashrc (without
# XLR8_NONCE no command text is sent).

if [ -n "${__xlr8_loaded-}" ]; then
    return 0
fi
__xlr8_loaded=1

# --- The user's startup files -------------------------------------------
# `--login` would ignore `--rcfile`, so a login shell (macOS, Git Bash) is
# emulated: /etc/profile and the first of the per-user login files.
if [ "${XLR8_BASH_LOGIN-}" = 1 ]; then
    unset XLR8_BASH_LOGIN
    if [ -r /etc/profile ]; then . /etc/profile; fi
    if [ -r ~/.bash_profile ]; then
        . ~/.bash_profile
    elif [ -r ~/.bash_login ]; then
        . ~/.bash_login
    elif [ -r ~/.profile ]; then
        . ~/.profile
    fi
else
    # What a plain interactive bash reads (Debian-style system bashrc first).
    if [ -r /etc/bash.bashrc ]; then . /etc/bash.bashrc; fi
    if [ -r ~/.bashrc ]; then . ~/.bashrc; fi
fi

case $- in
    *i*) ;;
    *) return 0 ;;
esac

# --- State ----------------------------------------------------------------
# The nonce and blocks flag move to unexported variables: child processes do not see them.
__xlr8_nonce="${XLR8_NONCE-}"
unset XLR8_NONCE
__xlr8_blocks=0
if [ "${XLR8_BLOCKS-}" = 1 ]; then
    __xlr8_blocks=1
fi
unset XLR8_BLOCKS
__xlr8_tmp="${BASH_SOURCE[0]%/*}/bash-cmd-$$"
__xlr8_at_prompt=0    # 1 between the prompt and the first command
__xlr8_running=0      # 1 after C, until D
__xlr8_histcmd=""     # HISTCMD at the last prompt (set once a prompt was seen)
__xlr8_last_hist=""   # history number of the last command text sent
__xlr8_pwd=""         # $PWD of the cached __xlr8_url
__xlr8_url=""

__xlr8_status() {
    return "$1"
}

# Builtin output into a variable without a fork: run the builtin with
# stdout to the per-shell file and read it back. Sets __xlr8_out.
#
# On Git Bash opening a file costs ~1 ms, so the file stays open on two
# descriptors (37 appends, 38 reads what was appended) and is only reopened,
# empty, every 64 KiB. Elsewhere it is opened per call: cheap, and nothing
# leaks into child processes.
__xlr8_bytes=-1
__xlr8_capture() {
    __xlr8_out=""
    if [ -z "${MSYSTEM-}" ]; then
        "$@" >"$__xlr8_tmp" 2>/dev/null || return 1
        IFS= read -r -d '' __xlr8_out <"$__xlr8_tmp"
        return 0
    fi
    if [ "$__xlr8_bytes" -lt 0 ] || [ "$__xlr8_bytes" -gt 65536 ]; then
        exec 37>"$__xlr8_tmp" 38<"$__xlr8_tmp" || return 1
        __xlr8_bytes=0
    fi
    "$@" >&37 2>/dev/null || return 1
    IFS= read -r -d '' __xlr8_out <&38
    __xlr8_bytes=$((__xlr8_bytes + ${#__xlr8_out}))
    return 0
}

# The line just entered: `history 1` without its number, or $1
# ($BASH_COMMAND) when the line did not reach the history (leading space
# with HISTCONTROL=ignorespace, a duplicate, history off). Sets __xlr8_text.
__xlr8_command_text() {
    local line num
    __xlr8_text=$1
    HISTTIMEFORMAT='' __xlr8_capture builtin history 1 || return 0
    line=$__xlr8_out
    line="${line#"${line%%[![:space:]]*}"}"
    num="${line%%[!0-9]*}"
    if [ -z "$num" ] || [ "$num" = "$__xlr8_last_hist" ]; then
        return 0
    fi
    __xlr8_last_hist=$num
    line="${line#"$num"}"
    line="${line:2}"
    __xlr8_text="${line%$'\n'}"
}

# VS Code escaping: `\` -> `\\`, `;` and bytes below 0x20 -> `\xHH`.
# Sets __xlr8_out.
__xlr8_escape() {
    case $1 in
        *['\;']* | *[[:cntrl:]]*) ;;
        *)
            __xlr8_out=$1
            return 0
            ;;
    esac
    # Bytes, not characters (changing the locale costs: only here).
    local LC_ALL=C s="$1" out="" c i
    for ((i = 0; i < ${#s}; i++)); do
        c="${s:i:1}"
        case $c in
            '\') out+='\\' ;;
            ';') out+='\x3b' ;;
            [[:cntrl:]])
                printf -v c '\\x%02x' "'$c"
                out+=$c
                ;;
            *) out+=$c ;;
        esac
    done
    __xlr8_out=$out
}

# Percent-encodes a path for OSC 7. Sets __xlr8_out.
__xlr8_urlencode() {
    case $1 in
        *[!A-Za-z0-9/._~:-]*) ;;
        *)
            __xlr8_out=$1
            return 0
            ;;
    esac
    local LC_ALL=C s="$1" out="" c i
    for ((i = 0; i < ${#s}; i++)); do
        c="${s:i:1}"
        case $c in
            [A-Za-z0-9/._~:-]) out+=$c ;;
            *)
                printf -v c '%%%02X' "'$c"
                out+=$c
                ;;
        esac
    done
    __xlr8_out=$out
}

# The OSC 7 URL, computed again only when $PWD changes.
__xlr8_cwd() {
    if [ "$PWD" != "$__xlr8_pwd" ]; then
        local path=$PWD
        # Git Bash: the Windows path (`C:/Users/me`) from the MSYS builtin.
        if [ -n "${MSYSTEM-}" ] && __xlr8_capture builtin pwd -W; then
            path="${__xlr8_out%$'\n'}"
        fi
        case $path in
            /*) ;;
            *) path="/$path" ;;
        esac
        __xlr8_urlencode "$path"
        __xlr8_url="file://${HOSTNAME-}$__xlr8_out"
        __xlr8_pwd=$PWD
    fi
}

# E (when the nonce is known) and C for the line being run, in one write.
__xlr8_start_marks() {
    __xlr8_command_text "$1"
    if [ -n "$__xlr8_nonce" ] && [ -n "$__xlr8_text" ]; then
        __xlr8_escape "$__xlr8_text"
        printf '\033]633;E;%s;%s\007\033]133;C\007' "$__xlr8_out" "$__xlr8_nonce"
    else
        printf '\033]133;C\007'
    fi
}

# DEBUG trap: the first command after the prompt starts the output.
__xlr8_debug() {
    local status=$?
    if [ "$__xlr8_at_prompt" = 1 ]; then
        case $BASH_COMMAND in
            __xlr8_*) ;;
            *)
                __xlr8_at_prompt=0
                __xlr8_start_marks "$BASH_COMMAND"
                __xlr8_running=1
                ;;
        esac
    fi
    if [ -n "${__xlr8_user_debug-}" ]; then
        __xlr8_status "$status"
        eval "$__xlr8_user_debug"
    fi
}

# Whether a line reached the history since the last prompt (only asked when
# no command ran). bash 4+: HISTCMD moved. bash 3.2 (macOS) reports HISTCMD=1
# inside PROMPT_COMMAND, so the number of `history 1` is compared there.
__xlr8_history_moved() {
    if [ "${BASH_VERSINFO[0]}" -ge 4 ]; then
        [ "${HISTCMD-}" != "$__xlr8_histcmd" ]
        return
    fi
    __xlr8_history_number
    [ -n "$__xlr8_num" ] && [ "$__xlr8_num" != "$__xlr8_last_hist" ]
}

# The number of the last history entry, in __xlr8_num ("" without one).
__xlr8_history_number() {
    local line
    __xlr8_num=""
    HISTTIMEFORMAT='' __xlr8_capture builtin history 1 || return 0
    line="${__xlr8_out#"${__xlr8_out%%[![:space:]]*}"}"
    __xlr8_num="${line%%[!0-9]*}"
}

# First in PROMPT_COMMAND: D for the command that ended, then OSC 7. They
# go out inside PS1 (__xlr8_prefix), in the same write as the prompt: every
# extra write costs on ConPTY.
__xlr8_precmd() {
    local status=$?
    __xlr8_at_prompt=0
    __xlr8_prefix=""
    if [ "$__xlr8_running" = 1 ]; then
        printf -v __xlr8_prefix '\033]133;D;%s\007' "$status"
        __xlr8_running=0
    elif [ -n "$__xlr8_histcmd" ] && __xlr8_history_moved; then
        # A line reached the history without a DEBUG trap (`( … )` runs in
        # a subshell): its marks, late.
        __xlr8_start_marks ""
        printf -v __xlr8_prefix '\033]133;D;%s\007' "$status"
    fi
    # bash 3.2: what the history file already held is not a new line.
    if [ -z "$__xlr8_histcmd" ] && [ "${BASH_VERSINFO[0]}" -lt 4 ]; then
        __xlr8_history_number
        __xlr8_last_hist=$__xlr8_num
    fi
    __xlr8_histcmd=${HISTCMD-}
    __xlr8_cwd
    printf -v __xlr8_prefix '%s\033]7;%s\007' "$__xlr8_prefix" "$__xlr8_url"
    if ! shopt -q promptvars; then
        # PS1 is not expanded: write the marks now.
        printf '%s' "$__xlr8_prefix"
        __xlr8_prefix=""
    fi
    return "$status"
}

__xlr8_prefix=""
__xlr8_ps1_a='\[${__xlr8_prefix}\033]133;A\007\]'
__xlr8_ps1_b='\[\033]133;B\007\]'

# Last in PROMPT_COMMAND: wrap PS1 again if the user's prompt code rebuilt it
# (or replace it with the minimal prompt in blocks mode).
__xlr8_postcmd() {
    local status=$?
    if [ "$__xlr8_blocks" = 1 ]; then
        PS1="$__xlr8_ps1_a$__xlr8_ps1_b"
    else
        case $PS1 in
            "$__xlr8_ps1_a"*) ;;
            *) PS1="$__xlr8_ps1_a$PS1$__xlr8_ps1_b" ;;
        esac
    fi
    __xlr8_at_prompt=1
    return "$status"
}

# --- Install --------------------------------------------------------------
# Keep the user's DEBUG trap (bash-preexec, atuin…) and run it after ours.
__xlr8_set_user_debug() {
    __xlr8_user_debug=$2
}
__xlr8_user_debug=""
if __xlr8_capture builtin trap -p DEBUG && [ -n "$__xlr8_out" ]; then
    eval "__xlr8_set_user_debug ${__xlr8_out#trap }"
fi
trap '__xlr8_debug' DEBUG

if [ "${#PROMPT_COMMAND[@]}" -gt 1 ]; then
    # bash 5.1+ array form.
    PROMPT_COMMAND=(__xlr8_precmd "${PROMPT_COMMAND[@]}" __xlr8_postcmd)
else
    PROMPT_COMMAND="__xlr8_precmd"$'\n'"${PROMPT_COMMAND-}"$'\n'"__xlr8_postcmd"
fi

# The command text file goes away with the shell.
__xlr8_exit() {
    builtin command rm -f -- "$__xlr8_tmp" 2>/dev/null
}
if __xlr8_capture builtin trap -p EXIT && [ -z "$__xlr8_out" ]; then
    trap '__xlr8_exit' EXIT
fi

# On an SSH host (SPEC 36) the scripts live in a temporary directory, removed
# once loaded; the capture file goes with it, so builtins are read through a
# command substitution there.
if [ -n "${XLR8_REMOTE_DIR-}" ]; then
    builtin command rm -rf -- "$XLR8_REMOTE_DIR"
    unset XLR8_REMOTE_DIR
    __xlr8_capture() {
        __xlr8_out=$("$@" 2>/dev/null)
    }
fi
