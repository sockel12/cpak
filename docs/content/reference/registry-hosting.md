---
title: Registry hosting
weight: 100
summary: A registry as a directory or on static storage.
---
Reading from a registry needs only static files: an index and archives, in the layout of the [protocol]({{< relref "reference/registry-protocol.md" >}}). Anything that serves such files can host a registry.

| Host | Tested |
|---|---|
| A plain directory, local or on a network share | yes |
| The `fracht-registry` server | yes |
| JFrog Artifactory, generic repository | no |
| Gitea | no |
| GitHub | no |

Artifactory, Gitea and GitHub have not been tested against real installations. The sections below follow from what fracht requests. Expect to adjust URLs and permissions.

## A plain directory

```text
/srv/fracht-registry/
├── config.json
├── archives/
│   └── base-0.1.0.fracht
└── ba/se/base            # index file of `base`
```

`config.json`:

```json
{"dl": "archives/{name}-{version}.fracht"}
```

A `dl` without a scheme is relative to the index root, so the directory can be moved or mounted anywhere. In `config.toml`:

```toml
[registries.default]
index = "/srv/fracht-registry"
```

`fracht publish` writes straight into the directory. It creates the archive and the index file, but not `config.json`. Write that once by hand; without it fracht reports that the registry has no `config.json`. Writers need write permission. There is no locking.

Put the directory behind any web server and it becomes an HTTP registry for reading.

## Direct-storage publishing

If `config.json` has no `api`, `fracht publish` writes the registry itself:

1. It reads the package's index file and refuses if the version is already there.
2. It `PUT`s the archive to the URL that `dl` gives.
3. It `PUT`s the whole new index file.

`fracht yank` reads the index file and `PUT`s it back with `yanked` changed. The host must accept `PUT` for both locations and allow replacing the index file. Two simultaneous publishes of one package are not protected: the later write of the index file wins and the other line is lost. Publish from one place, or run publishing jobs one at a time.

Credentials go only to the origin of the index.

## JFrog Artifactory

Create a generic repository, such as `fracht-generic`. Give the publishing user permission to deploy and to overwrite, because every publish replaces the package's index file.

Layout in the repository: `index/config.json`, the index files below `index/`, and `archives/<name>/<version>/<name>-<version>.fracht`.

`index/config.json`:

```json
{"dl": "https://artifactory.example.com/artifactory/fracht-generic/archives/{name}/{version}/{name}-{version}.fracht"}
```

`config.toml`:

```toml
[registries.default]
index = "https://artifactory.example.com/artifactory/fracht-generic/index/"
auth = "header:X-JFrog-Art-Api"
```

Put the API key as `token` in `credentials.toml`, or in `FRACHT_REGISTRY_DEFAULT_TOKEN`. `auth = "bearer"` with an access token and `auth = "basic"` with a user and password also work. Use an absolute `dl`: a relative one would be joined to the `index/` URL.

## Gitea

Serve the index from a repository as raw files, and store archives as generic packages or release attachments:

```toml
[registries.default]
index = "https://gitea.example.com/owner/fracht-index/raw/branch/main/"
```

```json
{"dl": "https://gitea.example.com/api/packages/owner/generic/{name}/{version}/{name}-{version}.fracht"}
```

For a private repository, set `auth` to a scheme your Gitea accepts and put the token in `credentials.toml`. Credentials go only to the origin of the index, so `dl` must be on the same origin.

Direct-storage publishing does not fit a git repository, because a `PUT` cannot commit the index file. Publish by hand:

```console
$ fracht package --index-line
    Packaged 4 files, 409 bytes, sha256 6551efcc... into build/package/base-0.1.0.fracht
{"name":"base","vers":"0.1.0","cxx-std":"17","deps":[],"sha256":"6551efcc...","yanked":false}
```

Upload `build/package/base-0.1.0.fracht` to the place `dl` names, append the line to the package's index file, and commit. To yank, change `"yanked":false` to `true` in that line.

## GitHub

The same scheme works with GitHub. Serve the index from `raw.githubusercontent.com` and keep the archives as release assets:

```toml
[registries.default]
index = "https://raw.githubusercontent.com/owner/fracht-index/main/"
```

```json
{"dl": "https://github.com/owner/fracht-archives/releases/download/{name}-{version}/{name}-{version}.fracht"}
```

Release downloads redirect to another host, and fracht does not send credentials to another origin. A private setup with the index on `raw.githubusercontent.com` and archives on `github.com` therefore cannot authenticate the archive downloads. Publish by hand as described for Gitea.
