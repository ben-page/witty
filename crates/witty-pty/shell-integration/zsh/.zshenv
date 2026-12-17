# Witty shell integration for zsh: the start-up hook.
#
# Witty starts zsh with ZDOTDIR pointing at this directory, so zsh reads this
# file instead of your .zshenv. It puts ZDOTDIR back as it was (unset if it
# was unset), reads your .zshenv from there, and loads witty-integration.zsh
# in interactive shells. zsh then reads your other start-up files as usual.
# To load the integration yourself instead, see witty-integration.zsh.

# Take the nonce out of the environment before your .zshenv runs, so nothing
# the start-up files start inherits it; witty-integration.zsh picks it up
# from here. Each variable is unexported after it is set: under allexport
# (in /etc/zsh/zshenv, say) an assignment exports, even `typeset +x v=…`.
if (( ${+WITTY_SHELL_INTEGRATION_NONCE} )); then
    builtin typeset -g __witty_zsh_nonce=$WITTY_SHELL_INTEGRATION_NONCE
    builtin typeset -g +x __witty_zsh_nonce
    builtin unset WITTY_SHELL_INTEGRATION_NONCE
fi

builtin typeset -g __witty_zsh_dir=${ZDOTDIR-}
builtin typeset -g +x __witty_zsh_dir
if (( ${+WITTY_ZSH_ZDOTDIR} )); then
    ZDOTDIR=$WITTY_ZSH_ZDOTDIR
    builtin unset WITTY_ZSH_ZDOTDIR
else
    builtin unset ZDOTDIR
fi

if [[ -f "${ZDOTDIR-$HOME}/.zshenv" ]]; then
    builtin source "${ZDOTDIR-$HOME}/.zshenv"
fi

if [[ -o interactive && -n "${__witty_zsh_dir}" ]]; then
    builtin source "$__witty_zsh_dir/witty-integration.zsh"
fi
builtin unset __witty_zsh_dir __witty_zsh_nonce
