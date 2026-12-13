# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)
#
# What uz's bash runs commands with, see shell.rs. Nothing here touches a
# file: it comes in on a pipe, fd 4, and where the shell ends up goes back on
# another, fd 3, which bash moves out of the command's way to `$__uz_fd`. `__uz_full` says how much: 0 for the model's commands, the
# directory and the environment; 1 for the user's, their shell's variables,
# options, aliases and functions too, after the prompt's hooks; 2 to read
# their bash at the start, its definitions, completions and history file.

__uz_ret() { return "$1"; }

# The prompt's hooks, as after a command at the prompt: zoxide's, mise's,
# direnv's. They see the command's status, and zoxide's tells a prompt from a
# script by the history option. HISTFILE is /dev/null meanwhile: a hook's
# `history -a` in a bash without the user's history settings would cut their
# history file to 500 lines.
__uz_hooks() {
  local __uz_rc=$1 __uz_hook HISTFILE=/dev/null
  set -o history
  for __uz_hook in "${PROMPT_COMMAND[@]}"; do
    __uz_ret "$__uz_rc"
    builtin eval -- "$__uz_hook"
  done </dev/null >/dev/null 2>&1
  set +o history
}

# The shell's own variables, as `declare -p` lines to run again in the next
# one: not the exported ones, which go in the environment, the ones bash keeps
# itself, the read-only ones, or the history's, which only a bash with the
# user's whole bashrc should have.
__uz_vars() {
  local __uz_n
  while IFS= builtin read -r __uz_n; do
    case $__uz_n in
      _ | BASH | BASH_* | BASHOPTS | BASHPID | COLUMNS | COMP_* | DIRSTACK | EPOCHREALTIME | \
        EPOCHSECONDS | EUID | FUNCNAME | GROUPS | HIST* | HOSTNAME | HOSTTYPE | IFS | LINENO | \
        LINES | MACHTYPE | OPTARG | OPTERR | OPTIND | OSTYPE | PIPESTATUS | PPID | RANDOM | \
        SECONDS | SHELLOPTS | SRANDOM | UID | __uz_*) continue ;;
    esac
    [[ ${!__uz_n@a} == *[xr]* ]] && continue
    builtin declare -p -- "$__uz_n"
  done < <(builtin compgen -v)
}

# The shell's functions but uz's, their names on the first line.
__uz_names() {
  local __uz_n
  while IFS= builtin read -r __uz_n; do
    case $__uz_n in __uz_*) ;; *) builtin printf '%s\n' "$__uz_n" ;; esac
  done < <(builtin compgen -A function)
}

__uz_functions() {
  local __uz_n
  while IFS= builtin read -r __uz_n; do
    builtin declare -f -- "$__uz_n"
  done < <(__uz_names)
}

# Writes where the shell is to `$__uz_fd`, NUL-separated: `uz-state`, then `pwd`
# and the directory, `env` and NAME=value for each exported variable and
# function, `options`, `aliases`, `vars`, `names` and `functions` from a full
# shell, `completions` and `histfile` at the start, and `end`. Once only: it
# runs after the command and again on the way out.
__uz_save() {
  local __uz_rc=$1 __uz_n __uz_v
  [[ -n ${__uz_saved-} || $__uz_full != [012] ]] && return "$__uz_rc"
  __uz_saved=1
  local -
  set +eu +o pipefail
  [[ $__uz_full == 1 ]] && __uz_hooks "$__uz_rc"
  {
    builtin printf 'uz-state\0pwd\0%s\0' "$PWD"
    if [[ $__uz_full != 2 ]]; then
      while IFS= builtin read -r __uz_n; do
        case $__uz_n in _ | PWD | SHLVL | __uz_*) continue ;; esac
        [[ -v $__uz_n ]] || continue
        builtin printf 'env\0%s=%s\0' "$__uz_n" "${!__uz_n}"
      done < <(builtin compgen -e)
      while builtin read -r _ _ __uz_n; do
        case $__uz_n in __uz_*) continue ;; esac
        __uz_v=$(builtin declare -f -- "$__uz_n")
        builtin printf 'env\0BASH_FUNC_%s%%%%=() %s\0' "$__uz_n" "${__uz_v#*$'\n'}"
      done < <(builtin declare -Fx)
    fi
    if [[ $__uz_full != 0 ]]; then
      builtin printf 'options\0%s\0' "$(builtin shopt -p)"
      builtin printf 'aliases\0%s\0' "$(builtin alias -p)"
      builtin printf 'vars\0%s\0' "$(__uz_vars)"
      builtin printf 'names\0%s\0' "$(__uz_names)"
      builtin printf 'functions\0%s\0' "$(__uz_functions)"
    fi
    if [[ $__uz_full == 2 ]]; then
      builtin printf 'completions\0%s\0' "$(builtin complete -p)"
      builtin printf 'histfile\0%s\0' "${HISTFILE-}"
    fi
    builtin printf 'end\0'
  } >&"$__uz_fd" 2>/dev/null
  return "$__uz_rc"
}
