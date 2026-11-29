<!--
License-Identifier: HGL
Copyright (C) The Usecode Authors (see AUTHORS)
-->

# infra

What runs on top of a usecode k3s cluster (`uc kube`): cert-manager for
Let's Encrypt certificates, a small nginx site on your domain so you
can see the whole path work end to end. Traffic comes in through the
edge, Envoy Gateway (`uc kube sync -t envoy_gateway`): its controller sits
on the controllers, and the Envoys that face the internet hold no
Kubernetes credentials at all. Your private container registry is one
more step on top: `uc kube sync -t registry` (below).

```
k8s/cert-manager/   chart values (the ClusterIssuer is the edge role's)
k8s/nginx/          nginx Deployment, Service, Gateway and routes (HTTPS, HTTP redirected)
dns.sh              points a name's A records at the nodes the edge answers on
bootstrap.sh        installs everything and updates DNS
```

Tools: `uc`, `kubectl`, `helm`, `cf` (Cloudflare CLI, mise `npm:cf`), `dig`.
Your settings live in `~/.bashrc.d/infra.sh`, credentials in
`~/.bashrc.d/cloudflare.sh`:

```bash
# ~/.bashrc.d/infra.sh
export INFRA_DOMAIN=example.com   # a zone on your Cloudflare account
```

## Bring it up

With your kube context on the cluster:

```bash
source ~/.bashrc.d/infra.sh
source ~/.bashrc.d/cloudflare.sh
lib/infra/bootstrap.sh
```

It installs the edge (`uc kube sync -t envoy_gateway`) and cert-manager,
points `$INFRA_DOMAIN` at the public IPv4 addresses of the nodes the edge
answers on, installs nginx, waits until public DNS agrees, and only then
adds the ClusterIssuer on a new cluster. Until the issuer exists
cert-manager asks Let's Encrypt for nothing, so it never validates against
stale DNS.

Running it again changes nothing. Added or replaced a node? Just
`lib/infra/dns.sh` to fix the records.

## The edge

`uc kube sync -t envoy_gateway` runs Envoy Gateway's controller on the
controllers and one Envoy on each ingress node (each worker, on a cluster
without zones). Every role gets its own Gateway for 443 on the one
`usecode` GatewayClass, so they all share one fleet of Envoys and one
load balancer, and the `edge` Gateway in `envoy-gateway-system` takes port
80: the roles' HTTP-to-HTTPS redirects and cert-manager's HTTP-01 answers.

On a cluster that still runs k3s's Traefik, Envoy waits behind it, since
Traefik's ServiceLB pods hold 80 and 443. The roles keep their Ingresses
for Traefik next to their Gateways until it's gone, so moving over is:

1. `uc kube sync`: Envoy Gateway, and every role's Gateway and routes.
   Run `k8s/cert-manager/install.sh` too, for its Gateway API support.
2. `uc kube traefik off cp-1 cp-2 cp-3` (every controller): it turns
   Traefik off one controller at a time, so etcd keeps its quorum, and
   waits for k3s to remove it. Envoy's ServiceLB pods take the ports,
   after a short outage. The hosts' daemons need to know the setting:
   `uc daemon install` them first if they're older than this.
3. `uc kube sync` again: the roles delete what they left for Traefik, the
   issuer answers through the edge, mail and DNS give up their own
   `LoadBalancer`s for TCP and UDP listeners on the edge, and every
   backend's namespace only takes connections from the Envoys.
4. `uc mail configure` right away: Stalwart takes the Envoys' PROXY
   protocol (mail through the edge fails until it does), and the mail
   name points at the edge. `mail/verify` tells when it's still to do.
5. `lib/infra/dns.sh` for each name, then check every host.

## Settings for `uc kube sync`

Everything below is switched on from your user config
(`~/src/github.com/<you>/config/config.yaml`, also at `~/.config/usecode`),
so a plain `uc kube sync` keeps the whole cluster in shape. Settings
for one cluster go under `kube.<context>`; settings at the top level count
for every cluster:

```yaml
kube:
  cp-1:
    registry_host: registry.example.com
    registry_dns_target: example.com
    obs_enabled: true
    obs_alert_webhook: https://agent.example.com/alerts
```

Want to try something once first? `-e key=value` wins over the config for
that run. A long config can be split up: `include: [kube.yaml]` (or a
directory of `*.yaml`) pulls other files in, and the including file wins.

## Your registry

A private registry for your own images, with its images on a 10Gi Hetzner
Cloud Volume, so it can move to another worker and take them along:

```yaml
kube:
  cp-1:
    registry_host: registry.example.com
    registry_dns_target: example.com
```

```bash
source ~/.bashrc.d/cloudflare.sh
uc kube sync -t registry
```

`registry_dns_target` makes the name a CNAME to your domain, so it follows
the workers by itself. Want more room? `registry_size: 50Gi` grows the
volume (it never shrinks).

The first run makes one login, user `usecode` with a random password, and
keeps it in a secret. Log in from your machine:

```bash
kubectl -n registry get secret registry-auth -o jsonpath='{.data.password}' \
  | base64 -d | docker login registry.$INFRA_DOMAIN -u usecode --password-stdin
docker tag myapp registry.$INFRA_DOMAIN/myapp:1
docker push registry.$INFRA_DOMAIN/myapp:1
```

To pull from it inside the cluster, give the namespace a pull secret:

```bash
kubectl -n myns create secret docker-registry registry \
  --docker-server=registry.$INFRA_DOMAIN --docker-username=usecode \
  --docker-password="$(kubectl -n registry get secret registry-auth -o jsonpath='{.data.password}' | base64 -d)"
```

and add `imagePullSecrets: [{name: registry}]` to the pod spec.

New password? Edit `password` in `registry/registry-auth`, then
`kubectl -n registry rollout restart deploy/registry`.

## Your object storage

S3-compatible object storage with [RustFS](https://rustfs.com), on a 10Gi
Hetzner Cloud Volume, so it can move to another worker and take your
buckets along. Handy for backups, uploads, or anything that speaks S3:

```yaml
kube:
  cp-1:
    rustfs_host: s3.example.com
    rustfs_dns_target: example.com
```

```bash
source ~/.bashrc.d/cloudflare.sh
uc kube sync -t rustfs
```

The S3 API is at `https://s3.example.com` (path-style), and inside the
cluster at `http://rustfs.rustfs.svc:9000`. The first run makes random
root keys and keeps them in a secret:

```bash
kubectl -n rustfs get secret rustfs-root -o jsonpath='{.data.access-key}' | base64 -d
kubectl -n rustfs get secret rustfs-root -o jsonpath='{.data.secret-key}' | base64 -d
```

From your machine, `uc fs cp` copies files and directories in and out,
the way `cp` and `scp` do: `<bucket>:` is a bucket, anything else is a local
path. It finds the name and the keys on the cluster, so there's nothing to
set up:

```bash
uc fs mb backups
uc fs cp db.tar.gz backups:2026/
uc fs cp -r scripts backups:
uc fs ls backups:2026/
uc fs cp backups:2026/db.tar.gz .
uc fs cp -r backups:scripts ~/restore/
uc fs rm -r backups:2026/
```

Copying the same directory again is quick: files that are already there
with the same content are skipped, so only what changed goes over the wire.

The web console stays private; `uc forward rustfs` brings it to
http://localhost:9001/rustfs/console/. Need more room? `rustfs_size: 50Gi` grows the
volume (it never shrinks).

## Your mail server

Your own mail, with [Stalwart](https://stalw.art) (SMTP, IMAP and JMAP in
one), on a 10Gi Hetzner Cloud Volume, so it can move to another worker
and take your mail along:

```yaml
kube:
  cp-1:
    mail_host: mail.example.com
    mail_node: worker-1        # optional: keep Stalwart on this worker
```

```bash
uc kube sync -t mail
```

The web admin is at `https://mail.example.com/admin`. The first run makes a
recovery admin, user `admin` with a random password:

```bash
kubectl -n mail get secret mail-admin -o jsonpath='{.data.password}' | base64 -d
```

Log in and go through Stalwart's wizard: use `mail.example.com` as the
hostname and keep the HTTP listener on 8080 (the edge talks to it). Then
add your domain, and let `uc mail configure` do the part that decides
whether your mail is trusted:

```bash
source ~/.bashrc.d/cloudflare.sh
uc mail configure -C     # see what it would change
uc mail configure
```

It points `mail.example.com` at the worker Stalwart answers on, and gives
each domain its MX, SPF, DKIM, DMARC (`p=reject`; `mail_dmarc_policy`
changes it), TLS reporting and the SRV records mail apps look for. It
also sets the workers' reverse DNS to the mail name on Hetzner, hands the
mail ports the Let's Encrypt certificate the cluster gets for the name, and
switches off Stalwart's own DNS, DKIM rotation and ACME, which would fight
it. A domain whose NS records aren't Cloudflare's gets the records to add
by hand instead. Run it again after adding a domain, once the certificate
is first issued, and if Stalwart moves to another worker.

The worker's address is the mail name's, so Stalwart moving would leave DNS
behind. `mail_node` pins it to one worker so that never happens; without
it, the role's check fails as soon as the mail name and the mail ports
disagree, and `uc mail configure` puts them back together.

Ports 25, 465, 587, 993 and 995 answer on the worker Stalwart runs on, so
it sees who's really sending. One thing only Hetzner can do: they block
outgoing mail on new projects until you ask.

Once you have an admin of your own, `mail_recovery_admin: false` drops the
recovery login (then give `uc mail configure` yours in `UC_MAIL_USER` and
`UC_MAIL_PASSWORD`). When cert-manager renews the certificate, run the role
again so Stalwart picks it up.

## Your name servers

Your own authoritative DNS, with [PowerDNS](https://www.powerdns.com),
when you'd like your zones to live on your cluster too. You get two name
servers that share nothing: each has its own SQLite database on its own
10Gi Hetzner Cloud Volume, and they never run on the same node, so losing
one leaves the other answering. They're on for every cluster, so a plain
`uc kube sync` (or just this part of it) sets them up:

```bash
uc kube sync -t dns
```

Rather not have them? `dns_enabled: false` at the top level of your
config turns them off everywhere, or under `kube.<context>` for one
cluster.

Like the edge on 80 and 443, port 53 (UDP and TCP) answers on every node
and hands each query to whichever instance is up, wherever it runs. So
your name servers are simply the workers `$INFRA_DOMAIN` already points
at. The volumes are spread over your locations (`dns_locations: [nbg1,
fsn1]` picks them), and `dns_instances: 3` adds one. There's nothing to
open in the hosts' firewalls: like 80 and 443, port 53 is forwarded to the
pods before the daemon's inbound chain sees it.

Then look after your zones with `uc dns`, which makes every change on
every name server:

```bash
uc dns servers                         # where they run and answer
uc dns zone add example.com            # ns1, ns2 on the workers, with glue
uc dns add example.com @ A 192.0.2.10
uc dns add example.com www CNAME @
uc dns add example.com @ MX '10 mail'
uc dns set example.com @ TXT 'v=spf1 mx -all'
uc dns rm example.com www CNAME
uc dns list example.com
```

`zone add` prints the name servers and glue to give your registrar. If a
name server was down while you changed something, `uc dns list` points out
where they disagree, and `uc dns sync --from pdns-1` catches the other one
up (`-C` shows what it would do first).

## Metrics, logs and alerts

A small monitoring stack with no Prometheus server and no UI to look after.
Everything goes through kubectl, which makes it easy for you and for your
agents to ask questions:

```yaml
kube:
  cp-1:
    obs_enabled: true
    obs_alert_webhook: https://agent.example.com/alerts
```

```bash
uc kube sync -t obs
```

You get node-exporter and kube-state-metrics, VictoriaMetrics to scrape
and keep them (30 days), vmalert with a handful of alerts (nodes, disks,
memory, volumes, crash loops), and VictoriaLogs with a collector on every
node for all container logs (14 days). Metrics and logs each sit on a 10Gi
Hetzner Cloud Volume, in two different locations: metrics in your primary
location, logs in the next one with workers. Losing a whole location costs
you one of them, never both. Want them elsewhere? `obs_metrics_location`
and `obs_logs_location` (e.g. `fsn1`, `hel1`). Only have workers in one
location? Set `obs_logs_location` to it and both live there.

For logs, `uc kube logs` is the easy way in. It shows every container on the
cluster in one stream, including pods that are already gone:

```bash
uc kube logs -f                         # everything, following
uc kube logs -p backend -f              # every backend-* pod
uc kube logs -n shop -e --since 24h     # a namespace's errors of the last day
uc kube logs pods -e --since 24h        # which pods had errors, and how many
uc kube logs timeout -healthz           # words, or any LogsQL filter
```

How busy is the cluster? `uc kube usage` shows CPU, memory, disk and
network per node, per namespace and for the busiest pods, next to what
they request. With `-w` the network shows up as bytes a second:

```bash
uc kube usage                           # the whole cluster
uc kube usage -n shop -t 20             # one namespace, the top 20 pods
uc kube usage -w                        # keep watching
```

To look around in a browser, `uc forward obs` puts vmui (metrics and your
dashboards), the logs UI and vmalert on localhost until you press Ctrl-C:

```bash
uc forward obs      # http://localhost:8428/vmui/, :9428/select/vmui/, :8880/
uc forward          # what else there is to forward, by namespace
```

It works for any namespace, your own apps too (`uc forward shop`), and picks
the same local ports every time, so bookmarks keep working.

With RustFS on the cluster, vmui's Dashboards tab shows dashboards you keep
in code: drop `.json` files in `~/.config/usecode/kube/<context>/dashboards`
(or wherever `obs_dashboards_dir` says) and run `uc kube sync -t obs`.
A `cluster.json` with nodes, workloads and volumes comes built in. Each file
is checked before it's uploaded, and shows up within a minute. The format is
[vmui's own](https://github.com/VictoriaMetrics/VictoriaMetrics/tree/master/app/vmui/packages/vmui/public/dashboards):

```json
{"title": "Shop", "rows": [{"panels": [
  {"title": "Requests", "width": 6, "expr": ["sum(rate(http_requests_total[5m]))"]}
]}]}
```

Or ask it directly:

```bash
kubectl get --raw '/api/v1/namespaces/obs/services/vmsingle:8428/proxy/api/v1/query?query=up'
kubectl get --raw '/api/v1/namespaces/obs/services/vlsingle:9428/proxy/select/logsql/query?query=_time:5m%20error&limit=20'
```

Your own apps get scraped once their Service (or Pod) has
`prometheus.io/scrape: "true"` and `prometheus.io/port: "<port>"`.
Firing alerts are POSTed to `<obs_alert_webhook>/api/v2/alerts`, the way
Alertmanager would get them; without a webhook they're still evaluated and
kept as the `ALERTS` series. More room or time: `obs_metrics_size`,
`obs_logs_size`, `obs_metrics_retention`, `obs_logs_retention`. Your own
alerts: `obs_alert_groups`, in the Prometheus rules format.

## Your workspaces

A dev box of your own on the cluster: Debian trixie (`lib/base`), your
SSH keys, sudo, and a home that stays. Handy for working close to the
cluster, for heavy builds your laptop would rather skip, or for a coding
agent that needs a place to run.

```bash
make -C lib/base push        # once, to your registry; again for a newer image
uc ws up                     # a workspace called dev, as you, with your ~/.ssh/*.pub
uc ws ssh                    # a shell in it
uc ws ssh -- -L 3000:localhost:3000   # with a port brought home
uc ws settings               # ssh config and VS Code, step by step
uc ws ls
uc ws stop                   # frees the cluster; /home stays
uc ws down dev --purge       # gone, home and all
```

`uc ws` is short for `uc workspace`. There's nothing to open on the
firewall: ssh goes through `kubectl port-forward`, so anyone who can reach
the cluster with kubectl reaches their workspace that way. Add the entry
`uc ws settings` prints to `~/.ssh/config` and VS Code's Remote - SSH
connects to it like to any other machine.

Make it bigger with `uc ws up --cpu 4 --memory 8Gi --size 50Gi` (the size
only counts when the volume is made). `workspace_size`,
`workspace_storage_class` and `workspace_image` under `kube.<context>` set
the defaults.

## Good to know

- DNS lists the ingress nodes, or the workers when the cluster has no
  ingress zone: those run an Envoy each. On a cluster without zones,
  ServiceLB still opens 80 and 443 on every node, control planes included,
  so keep that in mind for the firewall.
- The edge's load balancer listens on the nodes' IPv4 addresses only, so
  `dns.sh` removes AAAA records for the domain.
- The registry runs on one worker at a time, in the volume's location. If
  that worker goes away, it starts on another one there with the same
  images; with a single worker there, it waits for it to come back.
- The edge passes the registry's TLS straight through, and puts no time
  limit on a request to the other roles, so a big push or upload over a
  slow line goes through; Envoy only drops a connection that sits idle.
- Let's Encrypt allows 5 certificates per exact set of names per week; avoid
  rebuilding more often than that.
