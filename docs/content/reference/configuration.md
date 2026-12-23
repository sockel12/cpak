---
title: Configuration
weight: 60
summary: config.toml, credentials.toml, registries, mirrors and HTTP settings.
---
This page covers `config.toml` and `credentials.toml`: registries, authentication, mirrors, proxy and certificates. fracht has no built-in registry address. Without configuration, only the built-in googletest is available, and every other name is reported as not found in any source; `fracht add` then adds that no registry is configured.

## Files

| File | Scope |
|---|---|
| `~/.fracht/config.toml` | The user. Below `FRACHT_HOME` if set. |
| `.fracht/config.toml` in the package root, next to `Fracht.toml` | The package. Commit it so everyone shares it. In a [workspace]({{< relref "reference/workspaces.md" >}}), the one at the top. |
| `~/.fracht/credentials.toml` | Tokens and passwords of the user. Never in a package. |

fracht reads both `config.toml` files. Entries of the package replace entries of the user one by one: a registry, a mirror prefix or `timeout-seconds`. `proxy` and `ca-bundle` under `[http]` count only in your own `config.toml`; see [[http]](#http). A missing file is fine. A file that does not parse or has an unknown key is an error that names the file. For `credentials.toml`, the error gives the line, column and reason but not the text of the line, so a token does not end up on the screen or in a CI log.

A package's `config.toml` can define a registry or point one elsewhere, but it cannot send your credentials anywhere: see [Where credentials go](#where-credentials-go).

```toml
[registries.default]
index = "https://registry.example.com/index/"

[registries.company]
index = "https://artifactory.example.com/artifactory/fracht-generic/index/"
auth = "header:X-JFrog-Art-Api"

[mirrors]
"https://github.com/" = "https://mirror.example.com/github/"

[http]
proxy = "http://proxy.example.com:3128"
ca-bundle = "/etc/ssl/company-ca.pem"
timeout-seconds = 120
```

## [registries.NAME]

| Key | Type | Default | Meaning |
|---|---|---|---|
| `index` | string | required | URL of the index root, or a directory. `file://` URLs work. A relative directory is relative to the directory that holds the `config.toml`. |
| `auth` | string | `"none"` | How to send credentials: `none`, `bearer`, `basic` or `header:<Name>`. |

`NAME` follows the rules of package names: lowercase ASCII letters, digits, `-` and `_`, starting with a letter, at most 64 characters. fracht names directories in `~/.fracht` after it, so any other name is an error that names the file and the line. The registry `default` serves every dependency that names no registry. A dependency with `registry = "company"` needs `[registries.company]`; otherwise fracht stops and tells you to add it.

## Credentials

`credentials.toml`:

```toml
[registries.company]
token = "..."
index = "https://artifactory.example.com/artifactory/fracht-generic/index/"

[registries.intranet]
username = "ci"
password = "..."
```

| Key | Meaning |
|---|---|
| `token` | The token, for `bearer` and `header:<Name>`, or the password for `basic`. |
| `username`, `password` | For `basic`. |
| `index` | The index these credentials may go to. Only its origin (scheme, host and port) counts. Needed when the registry is defined only in a package's `.fracht/config.toml`. |

The environment variable `FRACHT_REGISTRY_<NAME>_TOKEN` replaces `token` of the file. `<NAME>` is the registry name in capitals, with every character that is not a letter or digit replaced by `_`: `my-corp` gives `FRACHT_REGISTRY_MY_CORP_TOKEN`. `FRACHT_REGISTRY_<NAME>_INDEX` names the index the credentials may go to, like `index` above. Credentials are not read from `config.toml`.

| `auth` | Header | Credential |
|---|---|---|
| `none` | none | none |
| `bearer` | `Authorization: Bearer <token>` | `token` |
| `basic` | `Authorization: Basic <base64 of username:password>` | `username` and `password`, or `token` if there is no password |
| `header:<Name>` | `<Name>: <token>`, such as `X-JFrog-Art-Api: <token>` | `token` |

### Where credentials go

The credentials of a registry go only to an origin that you named for that registry. fracht takes the first of:

1. `index` under `[registries.NAME]` in `credentials.toml`,
2. the environment variable `FRACHT_REGISTRY_<NAME>_INDEX`,
3. `index` under `[registries.NAME]` in your own `~/.fracht/config.toml`.

A registry that you define in your own `config.toml` therefore works as before. A package's `.fracht/config.toml` may define the registry or point it to another `index`. If that index is on the origin you named, the credentials are sent. If not, fracht uses the registry without credentials and prints a warning that names the file that points the registry there, the host the credentials are bound to, if any, and the line to add. `fracht publish` and `fracht yank` stop with that message instead. A cloned repository thus cannot send your token to a host of its choosing.

If a project you work on defines the registry and you hold the token, name its index once, next to the token:

```toml
[registries.company]
token = "..."
index = "https://artifactory.example.com/artifactory/fracht-generic/index/"
```

In CI, set `FRACHT_REGISTRY_COMPANY_INDEX` next to `FRACHT_REGISTRY_COMPANY_TOKEN`.

Even then, fracht sends the header only to the origin (scheme, host and port) of the registry's `index` in effect. That covers index files, `config.json`, and archive downloads and uploads on that origin. Requests to a `dl` or `api` on another origin, requests that a [mirror](#mirrors) sends to another origin, and redirects to another origin, go without it. If such a request is answered with 401 or 403, the error says where the credentials are sent. For a request that carried them, a 401 or 403 says that they were sent but not accepted, for example because the token lacks a permission. If archives need credentials, put index and archives on one origin.

A registry with `auth` set but no token still reads anonymously. The command fails only when the server answers 401 or 403, and the error says how to set a token. Some hosts, such as Gitea, answer 404 instead; fracht then reports that the registry has no `config.json` and that no token was sent. `fracht publish` and `fracht yank` need the token and fail at once without it.

## [mirrors]

Maps URL prefixes to replacements, for machines that reach the outside only through an internal copy. Every HTTP(S) download uses it: index files, archives, recipe sources, `url` dependencies and the URLs of git dependencies and their submodules. The longest matching prefix wins.

```toml
[mirrors]
"https://github.com/" = "https://mirror.example.com/github/"
```

This turns `https://github.com/fmtlib/fmt/archive/10.2.1.tar.gz` into `https://mirror.example.com/github/fmtlib/fmt/archive/10.2.1.tar.gz`. Checksums still apply, so a mirror cannot change a package. Errors name the URL that was requested, and the one it stands for.

Registry credentials are not sent to a mirror on another origin, just as they do not follow a redirect there. To use a mirror of a private registry, configure the mirror as the registry's `index` in your own `config.toml`.

## [http]

| Key | Default | Meaning |
|---|---|---|
| `proxy` | none | Proxy URL for all requests. Without it, fracht reads `ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY` from the environment, also in lower case. |
| `ca-bundle` | none | PEM file with the certificate authorities to trust. It replaces the built-in root certificates, so public hosts are trusted only if the bundle holds their roots. A relative path is relative to the directory that holds the `config.toml`. |
| `timeout-seconds` | `300` | Time limit for one request. |

`proxy` and `ca-bundle` are read only from your own `~/.fracht/config.toml` and the environment. Every request goes through the proxy and trusts the certificate authorities, also the requests that carry your credentials, so a package's `.fracht/config.toml` cannot choose them. If it sets one, fracht ignores it and warns:

```text
warning: /work/app/.fracht/config.toml: `proxy` under [http] is ignored; a package's settings cannot choose it, since requests that carry your credentials depend on it
  set it under [http] in /home/user/.fracht/config.toml, or set HTTPS_PROXY or HTTP_PROXY
```

For `ca-bundle`, the warning names `SSL_CERT_FILE` instead. `timeout-seconds` may be set by a package.

Without `ca-bundle`, `SSL_CERT_FILE` names the bundle, with the same effect. A bundle without a certificate is an error. fracht follows up to 10 redirects.

`--offline` and `FRACHT_OFFLINE` forbid all network access. Only `file://` URLs and directories still work.
