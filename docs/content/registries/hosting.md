---
title: Hosting a registry
weight: 30
---
Reading from a registry needs only static files: an index and archives, in
the layout of the [protocol reference]({{< relref "reference/registry-protocol.md" >}}).
Anything that serves such files can host a registry.

| Host | Tested |
|---|---|
| A plain directory (local or a network share) | yes |
| The `cpak-registry` server | yes |
| JFrog Artifactory, generic repository | **no** |
| Gitea | **no** |
| GitHub | **no** |

Everything below about Artifactory, Gitea and GitHub follows from what the
cpak code does with a registry (what it requests, in which order, with which
headers). None of the three was tried against a real installation. Expect to
have to adjust URLs and permissions.

## A plain directory

This is the simplest registry. Nothing runs; every developer, or a CI job,
points to the directory.

```
/srv/cpak-registry/
├── config.json
├── archives/
│   └── base-0.1.0.cpak
└── ba/se/base            # index file of `base`
```

`config.json`:

```json
{"dl": "archives/{name}-{version}.cpak"}
```

A `dl` without a scheme is relative to the index root, so this directory
can be moved or mounted anywhere. In `config.toml`:

```toml
[registries.default]
index = "/srv/cpak-registry"
```

`file:///srv/cpak-registry/` works as well. `cpak publish` writes straight
into the directory: it creates the archive and the index file, but not
`config.json`; write that once by hand (without it cpak says "registry
`default` has no config.json at ..."). There is no `api` key, so `cpak
publish` uses direct-storage publishing (below). Writers need write
permission; there is no locking.

Put the same directory behind any web server and it becomes an HTTP registry
for reading.

## The cpak-registry server

A small server that stores the files itself and offers the publish API. See
[The registry server]({{< relref "registries/server.md" >}}).

## Direct-storage publishing

For a registry without an `api`, `cpak publish` does what the server would do
itself, with plain requests:

1. read the index file of the package (`GET`); a version already in it is
   refused with status 409;
2. `PUT` the archive to the URL that `dl` gives for it;
3. `PUT` the whole new index file.

`cpak yank` is a read and a `PUT` of the index file. So the host must accept
`PUT` for both locations, and must let the index file, which exists after the
first publish, be replaced. Credentials are sent in the header of the
registry's `auth` setting, to the origin of the index only. Nothing protects against two simultaneous
publishes of the same package: the later `PUT` of the index file wins and
the other line is lost. Publish from one place, or serialise your CI jobs.

## JFrog Artifactory (generic repository)

What the code supports. Create a generic repository, for example
`cpak-generic`, and give the publishing user permission to deploy **and to
overwrite** (the index file of a package is replaced on every publish).

Layout in the repository: `index/config.json`, `index/<index files>` and
`archives/<name>/<version>/<name>-<version>.cpak`.

`index/config.json`:

```json
{"dl": "https://artifactory.example.com/artifactory/cpak-generic/archives/{name}/{version}/{name}-{version}.cpak"}
```

`config.toml`:

```toml
[registries.default]
index = "https://artifactory.example.com/artifactory/cpak-generic/index/"
auth = "header:X-JFrog-Art-Api"
```

with `token = "<API key>"` for `default` in `credentials.toml` (or
`CPAK_REGISTRY_DEFAULT_TOKEN`). `auth = "bearer"` with an access token and
`auth = "basic"` with user and password are the other options. With no `api`
key in `config.json`, publishing is direct-storage. Use an absolute `dl`
here, because a relative one would be joined to the `index/` URL. Index and
archives are on the same origin here, which is required if the archives need
credentials.

## Gitea

Gitea can serve files of a repository raw, and has generic packages and
release attachments for binaries. What the code supports is the same as above: the index
as static files, the archives wherever `dl` points. One layout that fits:
a repository `owner/cpak-index` holding `config.json` and the index files,
served as

```
index = "https://gitea.example.com/owner/cpak-index/raw/branch/main/"
```

with archives stored as generic packages or release attachments, and a `dl`
template that names them:

```json
{"dl": "https://gitea.example.com/api/packages/owner/generic/{name}/{version}/{name}-{version}.cpak"}
```

(The URL form is Gitea's, not something cpak checks.) For a private
repository set `auth` to what your Gitea accepts and put a token into
`credentials.toml`. Credentials are sent only to the origin of the index, so
the `dl` of a private setup must be on the same origin as the index.

Direct-storage publishing does not fit a git repository: the index file is
a file in git, and a `PUT` cannot commit it. Use `cpak package` and add the
index line yourself:

```
$ cpak package --index-line
    Packaged 4 files, 409 bytes, sha256 6551efcc... into build/package/base-0.1.0.cpak
{"name":"base","vers":"0.1.0","cxx-std":"17","deps":[],"sha256":"6551efcc...","yanked":false}
```

Upload `build/package/base-0.1.0.cpak` to the place `dl` names, append the
line to the package's index file (`ba/se/base`, one line per version), and
commit. To yank, change `"yanked":false` to `true` in that line.

## GitHub

The same scheme works with GitHub: an index repository served from
`raw.githubusercontent.com`,

```
index = "https://raw.githubusercontent.com/owner/cpak-index/main/"
```

and archives as release assets or files in the repository:

```json
{"dl": "https://github.com/owner/cpak-archives/releases/download/{name}-{version}/{name}-{version}.cpak"}
```

Release downloads redirect to another host; cpak follows redirects and does
not send credentials to another origin. Credentials are also sent only to the
origin of the index. A private setup with the index on
`raw.githubusercontent.com` and the archives on `github.com` therefore cannot
authenticate the downloads: the archives are requested without credentials.
Index and archives must be on one origin for that. Publishing is
manual as above (`cpak package --index-line`, upload the asset, commit the
index line).
