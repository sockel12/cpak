# Registry server

> Running fracht-registry.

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
| `--data <DIR>` | Directory for the index and the archives; created if it does not exist. Required. One server at a time may use a directory: a second one refuses to start. |
| `--listen <ADDR:PORT>` | Address to listen on, such as `127.0.0.1:8080`. Required. |
| `--base-url <URL>` | The URL under which clients reach the server, `http://` or `https://`, without spaces, `?`, `#`, `{` or `}`. A trailing `/` is dropped. Required. |
| `--token-file <PATH>` | File with the accepted tokens, one per line. Blank lines are ignored. |
| `--require-token-for-reads` | Require a token for downloads as well, not only for publishing. Needs at least one token. |
| `-h`, `--help` | Print help. |
| `-V`, `--version` | Print the version and, when known, the commit and its date. |

`--base-url` goes into `config.json`, so it must be the address clients use. Behind a proxy, give the public URL.

The environment variable `FRACHT_REGISTRY_TOKEN` adds one more token. A token is printable ASCII without spaces. Without any token, the server starts and prints `no token is configured: publishing is disabled`. It answers every API request with 401.

The server speaks plain HTTP/1.1 and closes the connection after every request. Uploads are limited to 64 MiB and need a `Content-Length` header, so a proxy in front must not use chunked uploads.

## What a token may do

Every token may do everything: publish a new version of any package, publish a new package under any name, and yank or unyank any version, also of packages that someone else published. The server does not record who published what, and there are no per-package owners or scopes.

So give tokens only to people and machines who may change every package in the registry. To keep groups apart that should not touch each other's packages, run one registry per such group, each with its own data directory, port and token file. Clients can use several registries at once, with `registry = "<name>"` on a dependency (see [configuration](https://sockel12.github.io/fracht/reference/configuration.md)). To take a token away, remove it from the token file and restart the server.

## Limits

The server is meant to run behind a reverse proxy, but it holds out on its own against single clients that are slow or greedy:

| Limit | Value | When it is reached |
|---|---|---|
| Request line and headers | 16 KiB, within 5 seconds in total | The connection is closed, or answered with 431 when the head is too large. |
| Open connections from one address | 32 | Further connections get 503 with `Retry-After: 1` and `this address already has 32 connections open to the registry; close some and try again`. |
| Connections waiting for their request to be handled | 128 | Further connections get 503 with `Retry-After: 1` and `the registry is busy with 128 other connections; try again in a moment`. |
| Requests handled at the same time | 16 | Others wait until one is done. |
| Upload | 64 MiB | 413. |
| What an upload unpacks to | 256 MiB, four times the upload limit | 400 and `the archive unpacks to more than 268435456 bytes, four times the 67108864 bytes this registry accepts as an upload; leave out what the package does not need`. |
| Uploads taken in at the same time | 2 | A third waits up to 30 seconds for a place, then gets 503 with `Retry-After: 30` and `the registry has been taking in 2 other uploads for 30 seconds; try again later`. |

A client that sends its request slowly holds up only itself: the request is read in full before one of the 16 threads that handle requests takes it.

The server checks an upload in memory, so the last three limits bound what uploads cost: about 640 MiB at most, whatever the number of clients.

Put a reverse proxy in front for what the server does not do:

- TLS and keep-alive.
- Many clients at once. Clients from many addresses can still fill the 128 places, and a client that downloads a large archive slowly holds one of the 16 threads for up to 10 minutes. A proxy that buffers requests and responses, as nginx does by default, and limits the rate per client takes both off the server.
- Behind a proxy, every connection comes from the proxy's address, so the limit of 32 per address applies to the proxy as a whole. Let it open no more than 32 connections to the server, with `max_conns=32` in nginx, for example.

## Data directory

```text
data/
├── fracht-registry.lock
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

Writes go through a temporary file and a rename, and reach the disk before the server answers: the archive and its directories first, then the index line, so that after a crash or a power cut an index line never names a missing archive, and a version the server answered 201 for is there. A temporary file has a name that cannot be guessed, starting with `.` and ending in `.tmp`, and it is always created new, never written through a link. At start, the server removes such files that an interrupted write left behind. Back up the directory as it is.

The server refuses to start if other users can write to the data directory or to a directory in it, because they could replace files with links or change what the registry serves:

```console
error: other users can write to `/var/lib/fracht-registry` (mode 775), so they could change what the registry serves; take that away with `chmod go-w /var/lib/fracht-registry`
```

The directories the server creates itself, the data directory included, are never writable by group or others, whatever the umask. A directory you make yourself with a umask of 002, the default for users on RHEL, CentOS and Fedora, is writable by its group and needs `chmod go-w` once.

While it runs, the server holds a lock on `fracht-registry.lock` in the data directory, which also holds its process id. A second server on the same directory would lose index lines, so it refuses to start:

```console
error: the data directory `/var/lib/fracht-registry` is in use by another registry server (process 4711); stop it, or give this one a directory of its own
```

The lock is released when the server ends, however it ends; the file stays.

## Use it

```toml
[registries.default]
index = "https://registry.example.com/index/"
auth = "bearer"
```

Put the token in `credentials.toml` or `FRACHT_REGISTRY_DEFAULT_TOKEN`. Without `--require-token-for-reads`, readers can omit `auth`. Only `fracht publish` and `fracht yank` need the token. The server accepts only `Authorization: Bearer` tokens, so `auth` must be `bearer` for publishing.

On upload, the server checks that the archive is valid, by the rules clients apply when they unpack it (among them, no two paths that differ only by case), that its `Fracht.toml` has the name and version of the URL, that all dependencies come from registries, and that the version does not exist yet. A new package whose name differs from an existing one only by `-` and `_`, such as `a_b` next to `a-b`, is refused with 409 and a message that names the existing package, as crates.io does, so that nobody can publish under a look-alike name. Packages that already exist under both spellings can still get new versions. Versions that differ only in build metadata, or in the case of the pre-release tag, count as the same version. Status codes are in the [protocol](https://sockel12.github.io/fracht/reference/registry-protocol.md).
