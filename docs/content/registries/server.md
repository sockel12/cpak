---
title: The registry server
weight: 40
---
`cpak-registry` is a small HTTP server, separate from `cpak`. It stores a
registry in a data directory, serves the index and the archives, and accepts
uploads and yanks through the publish API. It was tested with cpak.

## Running it

```
$ cpak-registry --data /var/lib/cpak-registry \
    --listen 127.0.0.1:8080 \
    --base-url https://registry.example.com \
    --token-file /etc/cpak-registry/tokens
serving `/var/lib/cpak-registry` on 127.0.0.1:8080 as https://registry.example.com
```

| Option | Meaning |
|---|---|
| `--data <DIR>` | Directory for the index and the archives; created if it does not exist. Required. Only one server may use a directory at a time. |
| `--listen <ADDR:PORT>` | Address to listen on, for example `127.0.0.1:8080`. Required. |
| `--base-url <URL>` | The URL under which clients reach the server, `http://` or `https://`, without spaces, `?`, `#`, `{` or `}`. A trailing `/` is dropped. It is written into `config.json`, so it must be what clients use (behind a proxy, the public URL). Required. |
| `--token-file <PATH>` | File with accepted tokens, one per line; blank lines are ignored. |
| `--require-token-for-reads` | Require a token for downloads as well. Needs at least one token. |
| `-V`, `--version`, `-h`, `--help` | |

The environment variable `CPAK_REGISTRY_TOKEN` adds one more token. A token
is printable ASCII without spaces. Without any token the server starts, says
"no token is configured: publishing is disabled", and answers every API
request with 401.

The server speaks plain HTTP/1.1 and closes the connection after every
request. For TLS, keep-alive and rate limits, put a reverse proxy in front,
and give `--base-url` the proxy's address. Uploads are limited to 64 MiB and
need a `Content-Length` header (the proxy must not use chunked uploads).

## The data directory

```
data/
├── index/
│   ├── config.json
│   └── ba/se/base
└── archives/
    └── base/0.1.0/base-0.1.0.cpak
```

`index/config.json` is rewritten at every start from `--base-url`:

```json
{
  "dl": "https://registry.example.com/archives/{name}/{version}/{name}-{version}.cpak",
  "api": "https://registry.example.com"
}
```

Writes go through a temporary file and a rename, so a crash does not leave a
half-written file. Back up the directory as it is.

## Using it

```toml
[registries.default]
index = "https://registry.example.com/index/"
auth = "bearer"
```

with the token in `credentials.toml` or `CPAK_REGISTRY_DEFAULT_TOKEN`. Without
`--require-token-for-reads`, readers can leave `auth` out; only publishing and
yanking need the token. A reader who sets `auth = "bearer"` without a token
still reads: cpak tries without credentials and fails only if the server
answers 401.

What the server checks on an upload: the archive is a valid `.cpak`, its
`Cpak.toml` has the same name and version as the URL, all its dependencies
are registry dependencies, and the version is not yet there (versions that
differ only in build metadata or in the case of the pre-release tag count as
the same). The details, with all status codes, are in the
[protocol reference]({{< relref "reference/registry-protocol.md" >}}).
