---
title: Registry server
weight: 90
summary: Running fracht-registry.
---
`fracht-registry` is an HTTP server, separate from `fracht`. It stores a registry in a data directory, serves the index and the archives, and accepts uploads and yanks.

## Run

```console
$ fracht-registry --data /var/lib/fracht-registry \
    --listen 127.0.0.1:8080 \
    --base-url https://registry.example.com \
    --token-file /etc/fracht-registry/tokens
serving `/var/lib/fracht-registry` on 127.0.0.1:8080 as https://registry.example.com
```

| Option | Meaning |
|---|---|
| `--data <DIR>` | Directory for the index and the archives; created if it does not exist. Required. One server at a time may use a directory. |
| `--listen <ADDR:PORT>` | Address to listen on, such as `127.0.0.1:8080`. Required. |
| `--base-url <URL>` | The URL under which clients reach the server, `http://` or `https://`, without spaces, `?`, `#`, `{` or `}`. A trailing `/` is dropped. Required. |
| `--token-file <PATH>` | File with the accepted tokens, one per line. Blank lines are ignored. |
| `--require-token-for-reads` | Require a token for downloads as well, not only for publishing. Needs at least one token. |
| `-h`, `--help` | Print help. |
| `-V`, `--version` | Print the version and, when known, the commit and its date. |

`--base-url` goes into `config.json`, so it must be the address clients use. Behind a proxy, give the public URL.

The environment variable `FRACHT_REGISTRY_TOKEN` adds one more token. A token is printable ASCII without spaces. Without any token, the server starts and prints `no token is configured: publishing is disabled`. It answers every API request with 401.

The server speaks plain HTTP/1.1 and closes the connection after every request. For TLS, keep-alive and rate limits, put a reverse proxy in front. Uploads are limited to 64 MiB and need a `Content-Length` header, so the proxy must not use chunked uploads.

## Data directory

```text
data/
├── index/
│   ├── config.json
│   └── ba/se/base
└── archives/
    └── base/0.1.0/base-0.1.0.fracht
```

The server rewrites `index/config.json` at every start from `--base-url`:

```json
{
  "dl": "https://registry.example.com/archives/{name}/{version}/{name}-{version}.fracht",
  "api": "https://registry.example.com"
}
```

Writes go through a temporary file and a rename. Back up the directory as it is.

## Use it

```toml
[registries.default]
index = "https://registry.example.com/index/"
auth = "bearer"
```

Put the token in `credentials.toml` or `FRACHT_REGISTRY_DEFAULT_TOKEN`. Without `--require-token-for-reads`, readers can omit `auth`. Only `fracht publish` and `fracht yank` need the token. The server accepts only `Authorization: Bearer` tokens, so `auth` must be `bearer` for publishing.

On upload, the server checks that the archive is valid, by the rules clients apply when they unpack it (among them, no two paths that differ only by case), that its `Fracht.toml` has the name and version of the URL, that all dependencies come from registries, and that the version does not exist yet. A new package whose name differs from an existing one only by `-` and `_`, such as `a_b` next to `a-b`, is refused with 409 and a message that names the existing package, as crates.io does, so that nobody can publish under a look-alike name. Packages that already exist under both spellings can still get new versions. Versions that differ only in build metadata, or in the case of the pre-release tag, count as the same version. Status codes are in the [protocol]({{< relref "reference/registry-protocol.md" >}}).
