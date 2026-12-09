# uc ci (Forgejo Actions on the cluster)

`uc ci` runs the Forgejo Actions jobs of your organizations and
repositories on your own cluster, one throwaway pod per job. A small
controller (`uc-ci serve`, a Deployment in `ci-system`) asks Forgejo for the
jobs waiting in each pool's scope, registers an ephemeral runner for each
(Forgejo 15 and up), and starts a pod in `ci` that runs
`forgejo-runner one-job --handle <job>` for exactly that job. The pod, its
token and its runner go once the job is done. Every command takes
`--context NAME` (or `UC_KUBE_CONTEXT`).

```bash
make -C lib/uc ci-push            # build the controller's image, push it to registry_host
uc ci enable                      # namespaces, policies, the uc-ci account's token, the controller
uc ci up usecode                  # a pool for the usecode organization's jobs
uc ci up ci-test --scope usecode/ci-test --label debian=debian:trixie --max 1
uc ci up usecode --max 4 --cpu 2 --memory 4Gi --timeout 90m
uc ci ls                          # the pools, and the jobs running now
uc ci logs 301 -f                 # follow job 301's runner (a job id or its pod)
uc ci check                       # prove the jobs reach no node
uc ci down ci-test                # remove a pool, its jobs and its runners
uc ci apply                       # deliver the pools from the user config
uc ci save                        # take in the pools the cluster has
uc ci disable                     # remove the controller, jobs and runners; keep the token
uc ci disable --purge             # and the token, the uc-ci account and ci-system
```

- Pools live in the user config first, `~/.config/usecode/kube/<context>/ci.yaml`:
  `up`, `down` and `save` write it, `up`, `down`, `apply` and `enable` deliver
  it to the `ci-system/ci-pools` ConfigMap, which the controller reads every
  five seconds.
- A pool has a scope (`ORG` or `OWNER/REPO`, default the pool's name), labels
  (`--label NAME=IMAGE`, repeatable, default `debian=<registry_host>/usecode-base:latest`),
  `--max` jobs at once (default 2), `--cpu`, `--memory` and `--timeout`
  (default 3h). `up` on an existing pool changes only what it is given.
  Every flag also works as `UC_<FLAG>` or under `uc:` in `config.yaml`.
- A workflow picks the image with `runs-on: <label>`. Steps run in the pod
  itself (the runner's `host` mode), as root in a user namespace of its own.
  The runner and a CA bundle are copied in from the controller's image, so
  any image with a shell works; JavaScript actions (`actions/checkout`) need
  `node`, which `usecode-base` has.
- The controller acts as the Forgejo account `uc-ci`, a site admin that
  `enable` makes once, with a token (`write:organization,write:repository`)
  kept in `ci-system/forgejo-token`. Its service account may only make, read
  and delete pods and secrets in `ci`, and read its pools.
- Job pods are untrusted (ADR-0001): on the `ci` zone's nodes, no service
  account token, `hostUsers: false`, Pod Security `baseline`, and the
  `ci-jobs` NetworkPolicy (the workspaces' one): DNS, the internet and the
  edge only. `uc kube sync` (task `ci/policy`) keeps it in step with the
  nodes.
- `uc ci check` (and `uc kube sync -C -t isolation`) probes every node, the
  metadata address and the Services from each ci node in a pool's image,
  and audits the job pods.
- A runner that fails before its job starts is tried again after 30s,
  doubling up to 15 minutes; the controller's log (`kubectl -n ci-system
  logs deploy/uc-ci`) shows the runner's last lines. Jobs whose pods are
  gone keep their logs in Forgejo.
- GitHub's workflows (`.github/workflows`) stay on GitHub; `uc ci` serves
  Forgejo only. Image builds without privileged mode (rootless BuildKit)
  aren't there yet.

`ask: true` for `uc ci down` and `uc ci disable`, and always for
`disable --purge`.
