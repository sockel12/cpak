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
| JFrog Artifactory OSS, generic repository | yes, 7.161.26, by `cargo xtask artifactory` |
| Gitea | yes, 28.5.0, by `cargo xtask gitea` |
| GitHub | no |

GitHub has not been tested against a real installation. Its section follows from what fracht requests. Expect to adjust URLs and permissions.

On these hosts nothing keeps a second package from taking a name that differs from an existing one only by `-` and `_`, such as `a_b` next to `a-b`; `fracht-registry` refuses it, so check new names yourself on any other host.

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

Credentials go only to the origin of the index, and only if you named that origin for them; see [Where credentials go]({{< relref "reference/configuration.md#where-credentials-go" >}}).

## JFrog Artifactory

One generic repository holds the index and the archives, and `fracht publish` and `fracht yank` write both. `cargo xtask artifactory` runs everything below against Artifactory OSS 7.161.26.

Create a local repository of the type generic, such as `fracht-generic`. Artifactory OSS has no REST API for creating repositories; use the web interface, or patch the configuration:

```console
$ curl --fail --user admin:PASSWORD --request PATCH \
    --header "Content-Type: application/yaml" \
    --data-binary $'localRepositories:\n  fracht-generic:\n    type: generic\n' \
    https://artifactory.example.com/artifactory/api/system/configuration
```

Layout in the repository:

```text
fracht-generic/
├── index/
│   ├── config.json
│   └── ba/se/base                     # index file of `base`
└── archives/
    └── base/0.1.0/base-0.1.0.fracht
```

`index/config.json`:

```json
{"dl": "../archives/{name}/{version}/{name}-{version}.fracht"}
```

Upload it once:

```console
$ curl --fail --user admin:PASSWORD --upload-file config.json \
    https://artifactory.example.com/artifactory/fracht-generic/index/config.json
```

`config.toml`:

```toml
[registries.default]
index = "https://artifactory.example.com/artifactory/fracht-generic/index/"
auth = "bearer"
```

### Credentials

Every kind of `auth` works, with the credentials in `credentials.toml` or the token in `FRACHT_REGISTRY_DEFAULT_TOKEN`. If the registry is defined in a package's `.fracht/config.toml` rather than in your own `config.toml`, also name its `index` next to the credentials, or in `FRACHT_REGISTRY_DEFAULT_INDEX`; see [Where credentials go]({{< relref "reference/configuration.md#where-credentials-go" >}}):

| `auth` | Credential |
|---|---|
| `bearer` | An access token, from the web interface or from `POST /access/api/v1/tokens` |
| `basic` | `username` and `password` of an Artifactory user |
| `header:X-JFrog-Art-Api` | An access token. Artifactory no longer creates API keys; it answers that their generation is deprecated, but the header still takes an access token. |

Reading needs the permission Read on the repository. Publishing and yanking also need Deploy/Cache and Delete/Overwrite, because every publish and every yank replaces the package's index file. Artifactory OSS manages users and permissions only in the web interface; its REST API for them is reserved for Artifactory Pro. The scenario covers the permissions only with tokens of the built-in group `readers` (Read on every repository), of a group without permissions and of the user `admin`, not with a user that may deploy but not overwrite.

Artifactory answers a request without credentials with 401, for files that exist and for files that do not. Credentials without the permission Read get 403, also for files that do not exist. Only with Read does a missing file give 404, which fracht reads as a package that does not exist. fracht shows the message of Artifactory's error, such as `Authentication is required` or `User token:reader is not permitted to deploy ...`, and says whether credentials were sent.

### Publishing

From the package directory:

```console
$ fracht publish
   Published base 0.1.0 to registry `default`
$ fracht yank 0.1.0
      Yanked base 0.1.0 in registry `default`
```

`fracht publish` reads the index file, `PUT`s the archive and then the whole index file. If it stops between the two, run it again: Artifactory replaces the archive with the same bytes. Two publishes of the same package at the same time can lose an index line; see [direct-storage publishing](#direct-storage-publishing).

Artifactory also replaces an archive that someone uploads again by hand. fracht checks every download against the `sha256` of the index, so a replaced archive is refused with an error that says the checksum differs, until the original bytes are back.

### What else matters

- `+` in a version with build metadata, such as `0.2.0+build.7`, stays literal in the archive's URL, and Artifactory stores it that way.
- Artifactory takes `.` and `..` in a URL literally and answers 404; fracht resolves them before it asks, so the relative `dl` above works.
- A folder URL without a trailing slash redirects to the same folder with one, under the Custom Base URL if one is set. If that base URL names another host than `index`, the credentials do not follow the redirect. A `dl` must name the archive file itself.
- Archives come as `application/octet-stream`, with `X-Checksum-Sha256`, `X-Checksum-Sha1` and `X-Checksum-Md5` headers; fracht does not use them. `HEAD` works.

Not covered by the scenario: Artifactory Pro and Cloud, other versions, HTTPS and a reverse proxy in front, and download redirects to cloud storage, which Artifactory OSS does not offer.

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

Put a Gitea access token in `credentials.toml` or in `FRACHT_REGISTRY_DEFAULT_TOKEN`, and if a package's `.fracht/config.toml` defines the registry, its `index` next to it or in `FRACHT_REGISTRY_DEFAULT_INDEX`. Reading needs a token with the scopes `read:repository` and `read:package`. `auth = "basic"` with the user name and the token as password works as well. An open registry needs no `auth`.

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
