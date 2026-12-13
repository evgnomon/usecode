# uz fs

Buckets and objects on the cluster's S3 storage (RustFS), with `cp`-like
paths: `<bucket>:<key>` is in a bucket, anything else is local. Every command
takes `--context NAME` or `UZ_KUBE_CONTEXT`.

```bash
uz fs ls                                 # the buckets
uz fs ls backups:2026/                   # one level under a prefix
uz fs ls -r backups:                     # everything
uz fs mb backups                         # make a bucket
uz fs cp db.tar.gz backups:              # backups:db.tar.gz
uz fs cp a.txt b.txt backups:2026/       # backups:2026/a.txt and b.txt
uz fs cp notes.md backups:today.md       # under another name
uz fs cp -r scripts backups:             # backups:scripts/...
uz fs cp backups:db.tar.gz .             # download into ./db.tar.gz
uz fs cp -r backups:scripts .            # into ./scripts/
uz fs cat backups:today.md               # print an object
uz fs rm backups:2026/a.txt
uz fs rm -r backups:2026/                # everything under a prefix
uz fs rb backups                         # remove a bucket once it's empty
```

`<bucket>:` or `<bucket>:<prefix>/` as the destination keeps the names;
`<bucket>:<key>` renames. `cp` skips a file the destination already has with
the same content (MD5 = ETag), so copying a directory again sends only what
changed. Nothing is deleted at the destination.

Another S3 than the cluster's:

```bash
UZ_FS_ENDPOINT=https://s3.example.com UZ_FS_ACCESS_KEY=... UZ_FS_SECRET_KEY=... uz fs ls
```

`rm`, `rm -r` and `rb` delete for good: `ask: true`.
