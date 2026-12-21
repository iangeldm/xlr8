# xlr8: the user's .zlogin with their ZDOTDIR, the last file of a login
# shell: ZDOTDIR stays theirs from here on (see .zshenv).
ZDOTDIR=$__xlr8_user_zdotdir
if [[ -r $ZDOTDIR/.zlogin ]]; then
    source "$ZDOTDIR/.zlogin"
fi
__xlr8_restore_zdotdir
# On an SSH host (SPEC 36) these files live in a temporary directory.
if [[ -n ${XLR8_REMOTE_DIR-} ]]; then
    command rm -rf -- "$XLR8_REMOTE_DIR"
    unset XLR8_REMOTE_DIR
fi
