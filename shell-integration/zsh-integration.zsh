# MonkeyShell shell integration for zsh — OSC 133 semantic prompt marks.
#
# Emits the FinalTerm/iTerm2 OSC 133 sequences (confirmed against the
# iTerm2 escape code reference and VS Code's shell integration docs):
#   OSC 133 ; A        — prompt start
#   OSC 133 ; B         — end of prompt, start of user input
#   OSC 133 ; C         — start of command execution
#   OSC 133 ; D [; N]   — command finished, optional exit code N
#
# How to enable: add this line near the END of your ~/.zshrc, after any
# prompt framework (oh-my-zsh, starship, etc.) is initialized:
#
#   source /path/to/monkeyshell/shell-integration/zsh-integration.zsh
#
# It is safe to source this after `eval "$(starship init zsh)"` or after
# oh-my-zsh: it never overwrites $PROMPT/$PS1, it only appends to it, and
# it does not touch precmd/preexec hooks that other tools already added.

if [[ -n "${MONKEYSHELL_SHELL_INTEGRATION:-}" ]]; then
    return 0
fi
[[ -o interactive ]] || return 0

typeset -g MONKEYSHELL_SHELL_INTEGRATION=1

__monkeyshell_osc133_report_and_start() {
    local exit_code=$?
    printf '\e]133;D;%s\a' "$exit_code"
    printf '\e]133;A\a'
}

__monkeyshell_osc133_preexec() {
    printf '\e]133;C\a'
}

__monkeyshell_osc133_mark_prompt_end() {
    # Some prompt frameworks (starship) set $PROMPT once to a persistent
    # scaffold containing a live command substitution, re-evaluated by zsh
    # on every render — appending our own mark to it every precmd would
    # accumulate duplicates forever. Others (oh-my-zsh themes) rebuild
    # $PROMPT from scratch each cycle, dropping anything appended before.
    # Checking for the marker already being present handles both safely.
    [[ "$PROMPT" == *'133;B'* ]] && return 0
    PROMPT="${PROMPT}%{$(printf '\e]133;B\a')%}"
}

typeset -ga precmd_functions
typeset -ga preexec_functions

precmd_functions=(__monkeyshell_osc133_report_and_start "${precmd_functions[@]}")
precmd_functions+=(__monkeyshell_osc133_mark_prompt_end)
preexec_functions+=(__monkeyshell_osc133_preexec)
