---
title: Configuring registries
weight: 10
---
A registry is where cpak looks up packages that are not path, git or URL
dependencies. Registries are configured in `config.toml`; cpak has no
built-in registry address. Without any configuration, only the built-in
googletest is available, and every other name is reported as "not found in
any source".

## Where the settings live

| File | Scope |
|---|---|
| `~/.cpak/config.toml` (below `CPAK_HOME` if set) | the user |
| `.cpak/config.toml` in the project root (next to `Cpak.toml`) | the project; commit it so everyone shares it |
| `~/.cpak/credentials.toml` | tokens and passwords of the user; never in a project |

Both `config.toml` files are read, and project entries win over the user's
entry by entry: a registry, a mirror prefix or an HTTP key of the project
replaces the same one of the user. A missing file is fine; a file that does
not parse, or has an unknown key, is an error that names the file.

```toml
[registries.default]
index = "https://registry.example.com/index/"

[registries.company]
index = "https://artifactory.example.com/artifactory/cpak-generic/index/"
auth = "header:X-JFrog-Art-Api"

[mirrors]
"https://github.com/" = "https://mirror.example.com/github/"

[http]
proxy = "http://proxy.example.com:3128"
ca-bundle = "/etc/ssl/company-ca.pem"
timeout-seconds = 120
```

### [registries.\<name\>]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `index` | string | required | URL of the index root, or a directory on disk. A `file://` URL works too. A relative directory is taken relative to the directory that holds the `config.toml` naming it (`.cpak/` for the project file). |
| `auth` | string | `"none"` | How to present credentials: `none`, `bearer`, `basic` or `header:<Name>`. |

The registry called `default` is the one every dependency without a
`registry` key uses.

## Which registry a dependency uses

1. A dependency in `Cpak.toml` with `registry = "name"` uses that registry.
2. A dependency without it uses `default`.
3. A dependency of a package from a registry, which has no `registry` of its
   own in the index, comes from the registry of the package that depends on
   it. (Publishing from a registry other than `default` warns about this.)
4. A package pinned to a place (`path`, `git`, `url`) never asks a registry.

Naming a registry that is not in `config.toml` is an error: "`fmt` is to come
from registry `company`, which is not configured; add [registries.company]
with its `index` to config.toml". The built-in googletest is offered under
`default` only.

## Credentials

Authentication is off unless the registry's `auth` says otherwise. For the
other schemes cpak needs a credential, and stops with an error naming the
variable and the file when it has none.

`credentials.toml`:

```toml
[registries.company]
token = "..."

[registries.intranet]
username = "ci"
password = "..."
```

The token can also come from the environment variable
`CPAK_REGISTRY_<NAME>_TOKEN`, where `<NAME>` is the registry name in capitals
with every character other than a letter or digit replaced by `_`
(`my-corp` gives `CPAK_REGISTRY_MY_CORP_TOKEN`). The variable replaces
`token` of the file. Credentials are not read from `config.toml`.

| `auth` | Header sent | Credential used |
|---|---|---|
| `none` | none | none |
| `bearer` | `Authorization: Bearer <token>` | `token` |
| `basic` | `Authorization: Basic <base64 of username:password>` | `username`, and `password` (or `token` if there is no password) |
| `header:<Name>` | `<Name>: <token>`, for example `X-JFrog-Art-Api` | `token` |

The header goes with the requests to the origin (scheme, host and port) of
the registry's `index` URL: index files, `config.json`, and archive
downloads and uploads on that origin. If `config.json` names a `dl` or `api`
on another origin, requests there go without it, and a redirect to another
origin is followed without it. If such a request is answered 401 or 403, the
error ends with
"the credentials of registry `NAME` are sent only to ORIGIN, where its
index is". So index and archives must be on the same origin if the archives
need credentials. Credentials are not printed.

A registry with `auth` set but no known token does not fail up front. Reads
are tried without credentials. Only if the registry answers 401 or 403 does
the command fail, and the error then says that no token is known for the
registry and how to set one. `cpak publish` and `cpak yank` to a network
registry fail at once with that error.

## Mirrors

`[mirrors]` maps URL prefixes to replacements, for machines that reach the
outside only through an internal copy. Every HTTP(S) download goes through
it: index files, archives, upstream sources of recipes, URL dependencies, the
`url` of git dependencies. Where several prefixes match, the longest wins.

```toml
[mirrors]
"https://github.com/" = "https://mirror.example.com/github/"
```

turns `https://github.com/fmtlib/fmt/archive/10.2.1.tar.gz` into
`https://mirror.example.com/github/fmtlib/fmt/archive/10.2.1.tar.gz`.
The checksum still has to match, so a mirror cannot change a package.

## HTTP

| Key | Default | Meaning |
|---|---|---|
| `proxy` | none | Proxy URL for all requests, for example `http://proxy.example.com:3128`. Without it, the HTTP library reads `ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY` (also in lower case) and `NO_PROXY` from the environment. (From the source of the library, ureq 3.6; not tested here.) |
| `ca-bundle` | none | PEM file with the certificate authorities to trust. It replaces the built-in root certificates, so public hosts are not trusted any more unless the bundle holds their roots too. |
| `timeout-seconds` | `300` | Time limit for a whole request. |

If `ca-bundle` is not set, the environment variable `SSL_CERT_FILE` names the
bundle, with the same effect. A bundle without a certificate is an error.
HTTPS uses rustls with the `ring` provider. Redirects are followed up to 10
times.

`--offline` (or `CPAK_OFFLINE` set to a non-empty value) forbids all network
access; only `file://` URLs and directories keep working.
