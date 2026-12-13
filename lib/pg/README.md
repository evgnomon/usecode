<!--
License-Identifier: HGL
Copyright (C) The Usecode Authors (see AUTHORS)
-->

# uz db pg

PostgreSQL CLI: start a local instance with podman, manage databases,
tables, columns, indexes and rows, dump DDL, and run SQL with JSON output.

```sh
make build        # ../../target/release/uz-db-pg
make link         # symlink into ~/.local/bin/uz-db-pg
make install      # install into $(PREFIX)/bin (default /usr/local)
```

## Configuration

Settings come from the nearest `.pg.json`, searched from the current directory
upwards. Missing keys use these defaults:

```json
{
  "container": "pg1",
  "network": "pgnet",
  "image": "docker.io/library/postgres:17",
  "password": "t6drtfyig7",
  "user": "admin",
  "port": 5432,
  "host": "localhost",
  "database": "postgres",
  "data_dir": "~/.local/share/pg/data"
}
```

`PGHOST`, `PGPORT`, `PGUSER`, `PGPASSWORD`, `PGDATABASE` and
`PGCONNECT_TIMEOUT` (seconds, default 10) override the connection settings.

## Commands

```sh
uz db pg kickstart [--force] [--no-pull]     # run postgres in podman
uz db pg db list | add NAME | drop NAME [--force]
uz db pg db save NAME [-o FILE]              # pg_dump | gzip
uz db pg db restore FILE [-n NAME] [--no-create] # gunzip | psql
uz db pg schema [DBNAME]
uz db pg tab list | add | drop | rename | copy [--no-data]
uz db pg col list | add TABLE COL string|number|bool|jsonb [--nullable --long --double --float --unsigned --fixed N --default EXPR] | drop | rename
uz db pg idx list | add TABLE COLS... [--unique] [--gin|--no-gin] [-n NAME] | drop NAME
uz db pg row list TABLE [-l N] | rm TABLE (ID | --all)
uz db pg dump [-d DB] [-s SCHEMA]            # DDL only
uz db pg query [FILE|DIR] [-f json|table]    # SQL from a file, a dir of *.sql, or stdin
echo 'select 1' | uz db pg                   # stdin runs as a query
```

Table-level commands accept `-d DATABASE` and `-s SCHEMA` (default `public`).
Status messages go to stderr; query results go to stdout as JSON.

A single statement is run as a prepared statement, so its results keep their
types in JSON. When the SQL has several statements, only the last statement's
result is printed, and its values come back as strings.
