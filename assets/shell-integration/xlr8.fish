# xlr8 shell integration for fish.
#
# xlr8 starts fish with `--init-command "source <this file>"`, which runs
# after the user's config.fish. It wraps the user's fish_prompt (it does not
# replace it) and listens to fish_preexec / fish_postexec to emit:
#
#   OSC 133;A / 133;B      prompt start / input start (around fish_prompt)
#   OSC 633;E;<cmd>;<nonce> command text (fish_preexec), before C
#   OSC 133;C              command output starts (fish_preexec)
#   OSC 133;D;<exit>       command finished (fish_postexec)
#   OSC 7;file://host/path current directory, at every prompt
#
# Everything here is fish builtins: no process is started per prompt.
#
# To integrate by hand: source this file at the end of config.fish (without
# XLR8_NONCE no command text is sent).

status is-interactive; or exit

if not set -q __xlr8_loaded
    set -g __xlr8_loaded 1

    # The nonce and blocks flag move to global, unexported variables: child
    # processes do not see them.
    set -g __xlr8_nonce "$XLR8_NONCE"
    set -e XLR8_NONCE
    set -g __xlr8_blocks 0
    if test "$XLR8_BLOCKS" = 1
        set -g __xlr8_blocks 1
    end
    set -e XLR8_BLOCKS

    # VS Code escaping: `\` -> `\\`, `;` and characters below 0x20 ->
    # `\xHH`.
    function __xlr8_escape
        set -l s (string replace -a -- '\\' '\\\\' $argv[1] | string collect)
        set s (string replace -a -- ';' '\\x3b' $s | string collect)
        if string match -qr -- '[\x01-\x1f]' $s
            # Literal control characters (no command substitution, which
            # would eat newlines) and their hex codes.
            set -l chars \x01 \x02 \x03 \x04 \x05 \x06 \x07 \x08 \x09 \x0a \x0b \x0c \x0d \x0e \x0f \x10 \x11 \x12 \x13 \x14 \x15 \x16 \x17 \x18 \x19 \x1a \x1b \x1c \x1d \x1e \x1f
            set -l codes 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f 10 11 12 13 14 15 16 17 18 19 1a 1b 1c 1d 1e 1f
            set -l i 0
            for c in $chars
                set i (math $i + 1)
                set s (string replace -a -- $c "\\x$codes[$i]" $s | string collect)
            end
        end
        printf '%s' $s
    end

    function __xlr8_preexec --on-event fish_preexec
        if test -n "$__xlr8_nonce"
            printf '\e]633;E;%s;%s\a' (__xlr8_escape $argv[1]) $__xlr8_nonce
        end
        printf '\e]133;C\a'
    end

    function __xlr8_postexec --on-event fish_postexec
        printf '\e]133;D;%s\a' $status
    end

    function __xlr8_return
        return $argv[1]
    end

    # The user's prompt, renamed; fish_prompt becomes a wrapper.
    functions -q fish_prompt
    and functions -c fish_prompt __xlr8_user_prompt

    if test "$__xlr8_blocks" = 1
        function fish_right_prompt
        end
    end

    function fish_prompt
        set -l last $status
        # Each path segment escaped on its own: `/` must stay as is.
        set -l path (string split -- / $PWD | string escape --style=url | string join /)
        printf '\e]7;file://%s%s\a' $hostname $path
        printf '\e]133;A\a'
        if test "$__xlr8_blocks" != 1; and functions -q __xlr8_user_prompt
            # The user's prompt sees the status of their command.
            __xlr8_return $last
            __xlr8_user_prompt
        end
        printf '\e]133;B\a'
    end
end

# On an SSH host (SPEC 36) this file lives in a temporary directory.
if set -q XLR8_REMOTE_DIR
    command rm -rf -- $XLR8_REMOTE_DIR
    set -e XLR8_REMOTE_DIR
end
