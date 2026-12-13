# uz sync, uz new and uz terminal

## uz sync

Configures this machine: packages, repositories, dotfiles, toolchains, run as
a graph of tasks in parallel. What it does comes from the user config
(`~/.config/usecode/config.yaml`) and the built-in roles. The profile
(`workstation`, `vm`, `wsl`, `dev_container`) is detected; `-p` picks one.

```bash
uz sync -C                               # what would change; always first
uz sync                                  # everything for the detected profile
uz sync -t dotfiles,git                  # only these tags
uz sync -t dot/tmux                      # link only the tmux dotfiles
uz sync -t docker -d                     # docker and everything it needs
uz sync -s apt,extrepo                   # skip these
uz sync -t upgrade                       # also the `never` upgrade tasks
uz sync -l -t 'git/clone:*'              # list the selected tasks
uz sync --list-tags                      # every tag
uz sync -e blueprint_user=alice          # a variable for the templates
uz sync -x -v                            # stop at the first failure, show every command
uz sync --roles lib/uz/roles             # roles from a checkout instead of built in
```

Tasks that need root run through `sudo -n`; when sudo wants a password they
fail, so tell the user to run `sudo -v` first (or run it themselves). A full
run takes a while: give it a long `timeout`.

`uz kube sync` is the same for the cluster kubectl points at (see
`cluster.md`).

## uz new

```bash
uz new script hello                      # ~/.local/bin/hello, sh, executable
uz new script tool -s py -p ./bin        # sh, bash, py, python or zig
uz new unit backup /usr/local/bin/backup           # writes ./backup.service
uz new unit web /usr/bin/myapp serve -d 'My app' -o ./web.service
sudo -n uz new unit web /usr/bin/myapp serve --enable   # install to /etc/systemd/system and enable
```

## uz terminal

Browser-style windows, tabs and splits in the terminal (shell alias `t`).

```bash
uz terminal window list | new work | open work | close work | rename work play
uz terminal tab list | new logs --in work | open logs | move logs --to play | close logs
uz terminal split right | down | list | close
```

`open` and the splits act on the user's terminal; from the agent, `list` is
safe, the rest only when the user asks.
