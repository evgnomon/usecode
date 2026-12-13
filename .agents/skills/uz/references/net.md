# uz net

Mesh networks, VPNs, firewalls and DNS lookups.

## uz net mesh (WireGuard)

The usual way: from the control node, in a usecode checkout, put hosts in the
mesh and hand them their config; the daemon on each sets it up.

```bash
uz net mesh add web1 [-endpoint HOST:PORT] [-ansible-host HOST]
                                   # next free tunnel address, a keypair, into the inventory
uz net mesh apply                  # every member gets its key and config
uz net mesh apply web1 web2        # only these
```

The host needs the daemon first (`uz daemon install`, see `cluster.md`).

By hand, on a host itself (as root):

```bash
uz net mesh export -out me.desc [-address CIDR] [-endpoint HOST:PORT]
uz net mesh import other.desc                     # peer with another host
uz net mesh forward web tcp 443                   # "I run this here"
uz net mesh forward web tcp 8443:peer1:443        # forward 8443 to peer1:443
uz net mesh unforward web
uz net mesh up | down | reload | status | validate   # [-config PATH]
uz net mesh pubkey
```

Config is `/etc/uz/config.toml` (0600, root); keys are under
`/etc/uz/wireguard`. Options take one dash: `-endpoint`, `-config`.

## uz net firewall

Default-deny inbound, IPv4 and IPv6, everything but SSH closed unless allowed.
Changes are kept in the inventory first (`usecode_firewall` in
`~/.config/usecode/inventory/host_vars/HOST.yml`), then go to
`/etc/uz/firewall.toml` on the host and the daemon reloads. Look there for a
host's firewall config (DDNS names in `wg_from`/`ssh_from` included), not
only on the host.

```bash
uz net firewall status web1
uz net firewall allow web1 tcp:443 tcp:80
uz net firewall allow web1 udp:8000-8100:10.0.0.0/8
uz net firewall unallow web1 tcp:80          # matched as written
uz net firewall ssh-port web1 2222           # keep this port open for SSH
uz net firewall ssh-from web1 bastion home.example.net   # SSH from these only
uz net firewall wg-from bastion home.example.net 198.51.100.0/24  # the bastion's allow-list
uz net firewall wg-from bastion --anyone     # open WireGuard again
uz net firewall keep-on-stop bastion         # rules stay when the daemon stops
uz net firewall keep-on-stop bastion --off   # open the host when it stops (default)
uz net firewall enable web1                  # turn default-deny on
uz net firewall disable web1                 # open the host
uz net firewall save [web1...]               # keep what the hosts have now in the inventory
uz net firewall apply [web1...]              # deliver the kept settings again
```

`ssh-from` and `wg-from` take addresses, CIDRs, inventory hosts and DNS
names (a home router's DDNS name): the daemon looks names up again every
minute. The mesh's members with an endpoint always reach WireGuard.

When the daemon stops, a host's rules go and every port opens, so a dead
daemon can't lock anyone out. `keep-on-stop` (for a bastion) keeps them,
and the mesh's tunnel with them; `status` says so. After a reboot the
rules are back once the daemon starts.

On a Kubernetes node the firewall also closes the NodePorts (30000-32767)
to all but the pods, the other nodes and the mesh (`UZ_NODEPORTS` in
`mangle PREROUTING`): kube-proxy sends them on before `INPUT` sees them.
To open one anyway, `allow` it. `status` shows a `nodeports` line, and
under Notes it warns about a node that takes SSH, the API or its NodePorts
from anyone.

Before `enable`, `ssh-from` or `wg-from` on a remote host, check with
`status` that you'd still get in, or you lock yourself out: `ask: true`.

## uz net ipsec

A full-mesh strongSwan VPN with certificates, run on each host:

```bash
sudo -n uz net ipsec --local-ip 203.0.113.1 --local-id @alpha \
  --virtual-ip 192.168.88.10/32 \
  --peer beta 203.0.113.2 @beta --peer gamma 203.0.113.3 @gamma \
  --cert-file alphaCert.pem --key-file alphaKey.pem --ca-file caCert.pem [--install]
```

Certificates can come from `uz secret cert` (see `secret.md`).

## uz net dig

`dig` that prints only the A records: `uz net dig example.com`. Other `dig`
arguments pass through.
