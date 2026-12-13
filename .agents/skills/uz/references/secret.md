# uz secret, uz secret cert and uz profile

## uz secret

Secret stores are ansible-vault files. A store has a name; with `-r`/`--repo`
it is the current repository's store, `<org>_<repo>[_NAME]` (where `uz vm`
and others find tokens like `hetzner.prod`).

```bash
uz secret gen                            # a random 32-char password
uz secret gen -l 20 --no-symbols
uz secret get -r                         # the repository's secrets as JSON
uz secret get -r -f hetzner.prod         # one field, like jq -r .hetzner.prod
uz secret get mystore -f api.token
uz secret ensure -r                      # make the store if missing, print its file
uz secret edit -r                        # opens $EDITOR: leave it to the user
uz secret rotate NAME                    # re-encrypt under a new password
```

Never print a secret's value back to the user unless they asked for it; use
it in the command (`HCLOUD_TOKEN=$(uz secret get -r -f hetzner.prod) ...`).

Files:

```bash
uz secret encrypt notes.txt              # -> notes.txt.asc, removes notes.txt once checked
uz secret decrypt notes.txt.asc          # -> notes.txt, keeps the .asc
uz secret decrypt -c notes.txt.asc       # to stdout
```

Both ask for a password on the terminal: give them to the user to run.

Backups of `~/.ssh`, `~/.gnupg` and `~/.kube`, with their modes:

```bash
uz secret backup [FILE]                  # <hostname>-secrets-<date>.tar.gz.asc, asks a password
uz secret backup --no-password --no-gpg out.tar.gz
uz secret restore FILE [--no-kube] [-f]  # keeps existing files unless -f
```

`uz secret server` / `uz secret serve`: the SSH-key authenticated secret
manager (`upsert`, `read`, `serve`); see its `-h`.

## uz secret cert

```bash
sudo -n uz secret cert trust registry.example.com:443   # trust the CA an endpoint serves
sudo -n uz secret cert trust --remove registry.example.com:443
uz secret cert trust --list [example.com]
```

`trust` installs into the system store, `/etc/containers/certs.d/<host:port>`
(podman) and `~/.pki/nssdb` (Chrome/Brave, restart it after). The endpoint has
to be live.

A local CA with server and client certificates, in `~/.x509/`:

```bash
uz secret cert init [--days 3650]               # the CA, once (--force recreates it: don't)
uz secret cert server web -d example.com -d www.example.com -i 192.0.2.10 [--p12]
uz secret cert client ada --email ada@example.com [--no-p12]
uz secret cert list [-v]
uz secret cert show web
uz secret cert verify web
uz secret cert nginx-config web --server-name example.com
uz secret cert delete web --force
```

`uz secret cert p12 KEYNAME` and `uz secret cert p12 fetch` bundle the zygote keys and
certificates as PKCS#12; `fetch` ssh-es to `controller.zygote`.

## uz profile

Switches this machine's profile: `~/.config/usecode/profiles/NAME.yaml` (or a
directory of that name), laid over `config.yaml`. Profiles nest
(`main/contract/client-1`).

```bash
uz profile                               # the profiles, the active one marked
uz profile laptop-wsl                    # switch, creating it if needed
uz profile main/contract/client-1 -y     # nested; -y: don't ask before making a GPG key
uz profile --off                         # back to the shared stores
```

A new profile may generate a GPG key and secret stores of its own: tell the
user before running it.
