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
| Gitea | yes, 28.5.0, by `cargo xtask gitea` |
| GitHub | no |

Artifactory and GitHub have not been tested against real installations. Their sections follow from what fracht requests. Expect to adjust URLs and permissions.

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

`fracht yank` reads the index file and `PUT`s it back with `yanked` changed. The host must accept `PUT` for both locations and allow replacing the index file. If it answers 405 to the `PUT` of the index file, fracht cannot write the index on that host, and the error says so; if the archive was uploaded already, it also says where. Change such an index by hand. Two simultaneous publishes of one package are not protected: the later write of the index file wins and the other line is lost. Publish from one place, or run publishing jobs one at a time.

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

The index is a git repository whose files Gitea serves as raw files, and the archives are generic packages. `cargo xtask gitea` runs everything below against Gitea 28.5.0.

Create a repository for the index, such as `fracht-index` with the branch `main`, and commit `config.json` at its top level:

```json
{"dl": "https://gitea.example.com/api/packages/owner/generic/{name}/{version}/{name}-{version}.fracht"}
```

`owner` is the user or organization that owns the packages. In `config.toml`:

```toml
[registries.default]
index = "https://gitea.example.com/owner/fracht-index/raw/branch/main/"
auth = "bearer"
```

Put a Gitea access token in `credentials.toml` or in `FRACHT_REGISTRY_DEFAULT_TOKEN`. Reading needs a token with the scopes `read:repository` and `read:package`. `auth = "basic"` with the user name and the token as password works as well. An open registry needs no `auth`.

### Private registry

Gitea grants access to a package by its owner, not by the repository: the packages of a public user or organization can be downloaded by anyone, even if the index repository is private. For a private registry, put the index repository and the packages under a private organization.

Gitea answers a request without credentials for a file of a private repository with 404, as if the file did not exist. fracht then reports that the registry has no `config.json`, and if `auth` is set but no token is known, it says that none was sent.

Credentials go only to the origin of the index, so keep `dl` on the same host name and port as `index`. A `dl` that names the same Gitea differently, such as `localhost` instead of `127.0.0.1`, is another origin and gets no token.

### Publishing

`fracht publish` and `fracht yank` cannot change this index. A raw file does not accept `PUT`, Gitea answers 405, and every change of the index is a git commit. `fracht publish` uploads the archive and then stops with an error that says so. Publish by hand instead, from the package directory, next to a clone of the index repository:

```console
$ fracht package --index-line >> ../fracht-index/ba/se/base
    Packaged 4 files, 409 bytes, sha256 6551efcc... into /home/me/base/build/package/base-0.1.0.fracht
$ curl --fail --user owner:TOKEN --upload-file build/package/base-0.1.0.fracht \
    https://gitea.example.com/api/packages/owner/generic/base/0.1.0/base-0.1.0.fracht
$ cd ../fracht-index
$ git add ba/se/base
$ git commit -m "base 0.1.0"
$ git push
```

`--index-line` prints the line on standard output and everything else on standard error, so the line can be appended to the index file directly. The path of the index file follows from the package name; see [package files]({{< relref "reference/registry-protocol.md#package-files" >}}). Uploading needs a token with `write:package`; `fracht publish` also reads the index and then needs `read:repository` as well.

Gitea answers 409 to a second upload of the same file, so an archive cannot be replaced. If `fracht publish` has uploaded the archive already, skip the `curl` step: `fracht package` packs the same bytes again.

To yank, change `"yanked":false` to `"yanked":true` in the line of the version, commit and push.

Gitea serves raw files of a public repository with `Cache-Control: public, max-age=21600`. fracht keeps no HTTP cache, but a caching proxy between fracht and Gitea can serve an old index file for up to six hours.

Release attachments, at `https://gitea.example.com/owner/repository/releases/download/<tag>/<file>`, can also hold archives, but they need a release per version, and `cargo xtask gitea` does not test them.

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
