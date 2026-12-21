# Registry hosting

> A registry as a directory or on static storage.

Reading from a registry needs only static files: an index and archives, in the layout of the [protocol](https://sockel12.github.io/fracht/reference/registry-protocol.md). Anything that serves such files can host a registry.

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

1. It reads the package's index file and refuses if the version is already there. Versions that differ only in build metadata, or in the case of the pre-release tag, count as the same version, as on `fracht-registry`.
2. It claims the version: it `PUT`s the whole index file with a new line for the version that is marked as yanked, so that nobody resolves to it yet.
3. It `PUT`s the archive to the URL that `dl` gives. If that fails, it takes the claim back.
4. It `PUT`s the index file again with the line no longer yanked.
5. It reads the archive back and uploads it again if it is not the one in the index.

`fracht yank` reads the index file and `PUT`s it back with `yanked` changed. Both leave the lines of other versions as they read them, keys they do not know included. The host must accept `PUT` for both locations and allow replacing the index file. If it answers 405 to the `PUT` of the index file, fracht stops before it uploads anything, and the error says that the index must be changed by hand.

If a publish stops after its claim, the line stays yanked. Running the same publish again finishes it; a different archive for that version is refused.

Credentials go only to the origin of the index, and only if you named that origin for them; see [Where credentials go](https://sockel12.github.io/fracht/reference/configuration.md#where-credentials-go).

### Several publishers

A file host replaces the whole index file on every `PUT`. Two writers that read the file at the same moment each write back their own copy, and the later one drops the line of the other. fracht defends against that in every write of the index file:

- It sends the `PUT` with `If-Match` and the `ETag` it read, or with `If-None-Match: *` if the file did not exist. A host that honors these answers 412 to a stale write, and fracht reads the file again and merges. A host that ignores them takes the write as usual.
- After every write it reads the file back, and again after a pause of 250 to 350 ms. If the change is missing, another writer overwrote it; fracht reads the file again, applies the change once more and writes it, up to six times with short, random pauses. The output then says how many more times it wrote.
- If another writer has claimed the same version with another archive, the publish that sees it stops with `someone else published this version at the same moment` and uploads nothing.

What remains: a write that started from a copy read before fracht's last write, and that lands after fracht's second check, still drops the line, and nobody notices. On a host without conditional writes, that needs a writer whose read and write are more than about a quarter of a second apart, while another publish or yank of the same package runs. For two publishes of the same version with different archives, the same timing lets the later claim replace the earlier one unnoticed. The earlier publish then uploads its archive before it finds out and fails. If its upload lands after the other publish has checked its archive, the archive no longer matches the index, and downloads of that version fail with a checksum error. The failing publish says so; the version's publisher must upload the archive again, or yank the version.

Artifactory ignores the conditions (see [measurements](https://sockel12.github.io/fracht/reference/registry-hosting.md#concurrent-publishes)), and a plain directory has none. A host that honors them closes both windows.

So with several publishers:

- Publishes of different packages never interfere, because each package has its own index file.
- For the same package, run the jobs one at a time if you can, for example in one CI queue, and check the index after a burst of releases.
- For guaranteed results, use the [publish API](https://sockel12.github.io/fracht/reference/registry-protocol.md#publish-api) of `fracht-registry`. It serializes all writes of one server process; do not run two servers on the same directory.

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

Every kind of `auth` works, with the credentials in `credentials.toml` or the token in `FRACHT_REGISTRY_DEFAULT_TOKEN`. If the registry is defined in a package's `.fracht/config.toml` rather than in your own `config.toml`, also name its `index` next to the credentials, or in `FRACHT_REGISTRY_DEFAULT_INDEX`; see [Where credentials go](https://sockel12.github.io/fracht/reference/configuration.md#where-credentials-go):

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

`fracht publish` claims the version in the index file, `PUT`s the archive and completes the line, as described under [direct-storage publishing](https://sockel12.github.io/fracht/reference/registry-hosting.md#direct-storage-publishing). If it stops in between, run it again.

Artifactory also replaces an archive that someone uploads again by hand. fracht checks every download against the `sha256` of the index, so a replaced archive is refused with an error that says the checksum differs, until the original bytes are back.

### What else matters

- `+` in a version with build metadata, such as `0.2.0+build.7`, stays literal in the archive's URL, and Artifactory stores it that way.
- Artifactory takes `.` and `..` in a URL literally and answers 404; fracht resolves them before it asks, so the relative `dl` above works.
- A folder URL without a trailing slash redirects to the same folder with one, under the Custom Base URL if one is set. If that base URL names another host than `index`, the credentials do not follow the redirect. A `dl` must name the archive file itself.
- Archives come as `application/octet-stream`, with `X-Checksum-Sha256`, `X-Checksum-Sha1` and `X-Checksum-Md5` headers; fracht does not use them. `HEAD` works.

### Behind a reverse proxy with HTTPS

Put the proxy in front as JFrog describes it for nginx: no limit on the body size, and the headers that tell Artifactory its public address:

```nginx
client_max_body_size 0;
location / {
    proxy_pass http://artifactory:8082;
    proxy_read_timeout 900;
    proxy_set_header Host $http_host;
    proxy_set_header X-JFrog-Override-Base-Url $http_x_forwarded_proto://$host:$server_port;
    proxy_set_header X-Forwarded-Port $server_port;
    proxy_set_header X-Forwarded-Proto $http_x_forwarded_proto;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
}
```

Set `$http_x_forwarded_proto` to `$scheme` when the client did not send it. Set the Custom Base URL to the https address, too. Artifactory's own redirects, such as a folder URL without its trailing slash, then lead to the https address and keep the credentials. Use the https address in `index`.

If a certificate authority of your own issued the proxy's certificate, put that authority's certificate in a PEM file and name it in `config.toml`, or in `SSL_CERT_FILE`:

```toml
[http]
ca-bundle = "/etc/ssl/company-ca.pem"
```

The bundle replaces the built-in authorities; it does not add to them. Without it, fracht stops with:

```text
error: registry `default`: https://artifactory.example.com/artifactory/fracht-generic/index/config.json: the server's certificate is refused: UnknownIssuer
  if a certificate authority of your own issued it, set `ca-bundle` under [http] in config.toml, or SSL_CERT_FILE, to a PEM file with that authority's certificate
```

A URL with another host name than the certificate's, such as `localhost` for a certificate of `127.0.0.1`, is refused with `certificate not valid for name "localhost"` and the advice to use the host name that the certificate is issued for.

If `index` still names the plain http address and the proxy redirects it to https, fracht follows the redirect but sends no credentials there, because https is another origin. A registry that needs credentials then answers 401, and fracht says that the credentials go only to the http address and that a registry moved to https needs https in its `index`.

Uploads of several MiB go through the proxy unchanged; `cargo xtask artifactory` publishes a package of 4 MiB through nginx 1.31.11.

### Concurrent publishes

Artifactory ignores `If-Match`, `If-None-Match: *` and `If-Unmodified-Since` on `PUT` and replaces the file with 201 in every case. `X-Checksum-Sha256` on a `PUT` only checks the upload itself. So the index file has no compare-and-swap, and the checks after writing described under [several publishers](https://sockel12.github.io/fracht/reference/registry-hosting.md#several-publishers) are what keeps the lines. Measured locally against Artifactory OSS 7.161.26, each round a new package published by several processes at the same moment:

| Writers | Before | Now |
|---|---|---|
| 2 | 30 of 60 lines lost in 30 rounds | none of 100 lost in 50 rounds; 51 publishes wrote the index again |
| 8 | 210 of 240 lines lost in 30 rounds | none of 800 lost in 100 rounds; 708 wrote again |
| 16 | not measured | none of 480 lost in 30 rounds; 456 wrote again |

Without the second check after a pause, 16 writers lost 3 lines in 30 rounds. Two publishes of one version with different archives both succeeded in 10 of 10 rounds before; now one of them fails in 20 of 20 rounds, and the other one's archive is the one in the index. A yank at the same moment as a publish of another version was lost in 10 of 10 rounds before, and in none of 20 now.

Not covered by the scenario: Artifactory Pro and Cloud, other versions, other reverse proxies, and download redirects to cloud storage, which Artifactory OSS does not offer.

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

`fracht publish` and `fracht yank` cannot change this index. A raw file does not accept `PUT`, Gitea answers 405, and every change of the index is a git commit. `fracht publish` stops at the index with an error that says so, before it uploads anything. Publish by hand instead, from the package directory, next to a clone of the index repository:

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

`--index-line` prints the line on standard output and everything else on standard error, so the line can be appended to the index file directly. The path of the index file follows from the package name; see [package files](https://sockel12.github.io/fracht/reference/registry-protocol.md#package-files). Uploading needs a token with `write:package`; `fracht publish` also reads the index and then needs `read:repository` as well.

Gitea answers 409 to a second upload of the same file, so an archive cannot be replaced.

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
