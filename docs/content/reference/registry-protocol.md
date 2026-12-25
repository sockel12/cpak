---
title: Registry protocol
weight: 110
summary: Index format, config.json, archives and the publish API.
---
A fracht registry is a set of files reachable over HTTP(S), `file://` or as a directory path. Reading needs only static file hosting. The publish API is optional and only the `fracht-registry` server offers it.

## Index

The index root is the `index` URL or directory of the registry. fracht adds a trailing `/` if it is missing. A request for a file below it is a `GET` or a file read. A missing file (HTTP 404 or 410, or no such file) means the package does not exist. Because some hosts answer 404 for every file of a private repository when a request has no credentials, fracht then also reads `config.json`; if that is missing too, the error says that the registry has no `config.json` instead of reporting the package as not found. Any other failing status is an error.

### config.json

```json
{
  "dl": "https://example.com/archives/{name}/{version}/{name}-{version}.fracht",
  "api": "https://example.com"
}
```

| Key | Meaning |
|---|---|
| `dl` | Required. Download URL template. fracht replaces `{name}`, `{version}` and `{sha256}`, the last with the 64 hexadecimal digits from the index. It may point to another origin; requests there carry no credentials. |
| `api` | Base URL of the publish API, without a trailing slash. Leave it out for a static registry. |

A `dl` or `api` without `://` that does not start with `/` is relative and joined to the index root; for an HTTP registry, fracht resolves `.` and `..` in the result itself, since not every server does. Any other value is used as it is. For an index reached over HTTP(S), that must be an `http://` or `https://` URL: a registry on the network may not name files on the machine that reads it. An absolute path or a `file://` URL there stops every command that needs it:

```text
error: registry `default`: `dl` in its config.json is `file:///home/user/.bashrc`, which is neither an http or https URL nor relative to the index; a registry on the network may not name files on this machine
  ask the registry's operators to correct config.json, or check `index` under [registries.default] in config.toml
```

A registry that is a directory or a `file://` URL may name absolute paths and `file://` URLs. fracht keeps a copy of `config.json` and of every package file it read for offline use, including the answer that a package does not exist. Unknown keys are ignored.

### Package files

Each package has one file below the index root. Its path depends on the length of the name.

| Name length | Path | Example |
|---|---|---|
| 1 | `1/{name}` | `1/a` |
| 2 | `2/{name}` | `2/ab` |
| 3 | `3/{first letter}/{name}` | `3/f/fmt` |
| 4 or more | `{letters 1-2}/{letters 3-4}/{name}` | `sp/dl/spdlog` |

The file holds one JSON object per line, one line per version, in any order. Blank lines are ignored. An invalid line makes the whole file an error that names the line.

```json
{"name":"spdlog","vers":"1.14.1","cxx-std":"11","deps":[{"name":"fmt","req":"^10"}],"sha256":"…","yanked":false}
```

| Key | Meaning |
|---|---|
| `name` | Package name: lowercase letters, digits, `-` and `_`; starts with a letter; at most 64 characters. |
| `vers` | SemVer 2.0 version. |
| `cxx-std` | Optional. The oldest C++ standard the version needs of the packages that use it: `98`, `11`, `14`, `17`, `20`, `23` or `26`, or `gnu98` … `gnu26` as the package names it. Only the number counts when versions are chosen. Absent for a package without `cxx-std`, and for a library in C whose only C++ is its tests, its `main` or its programs. A version without it fits any standard. |
| `deps` | Optional. Dependencies, each with `name`, `req` (a version requirement) and optionally `registry`, the configured name of another registry, `optional` (`true` if it is [optional]({{< relref "reference/manifest.md#optional-dependencies" >}})), `features` (the features asked of it) and `default-features` (`false` if its `default` is left off). Each of the last three is written only where it differs from its default: `false`, empty and `true`. `target` (the condition of a dependency that only some systems need, such as `cfg(unix)`; see [Conditional dependencies]({{< relref "reference/manifest.md#conditional-dependencies" >}})), written only for a conditional dependency. A dependency without `target` is unconditional. Development dependencies are not listed. |
| `build-deps` | Optional. The [`[build-dependencies]`]({{< relref "reference/manifest.md#build-dependencies" >}}), the packages whose programs the version's `[[generate]]` steps run, in the form of `deps`. Clients resolve them with the other packages, one version of each for the whole build. |
| `features` | Optional. The package's [`[features]`]({{< relref "reference/manifest.md#features" >}}) table as written, such as `{"default":["tls"],"tls":["dep:openssl","curl/ssl"]}`. |
| `sha256` | SHA-256 of the archive, 64 lowercase hexadecimal digits. |
| `yanked` | Optional, default `false`. `true` hides the version from new resolutions. Lockfiles that name it keep working. |
| `v` | Optional, default `1`. The format of the line. A line that uses `features`, `optional`, `features` of a dependency or `default-features` says `2`; a line with `build-deps` says `3`; a line in which a dependency has `target` says `4`, so that a client that does not know them passes over the version rather than build it without its tools. A client reads `v` before anything else of the line and passes over lines of a format newer than it knows, as if the version were not published, rather than read them wrong; the rest of such a line may have any shape. `fracht publish` and `fracht yank` keep these lines as they are and do not publish a version that one of them has. A line of a format the client knows that it cannot read fails the whole file, so that no version goes missing unnoticed. |

```json
{"name":"http","vers":"1.0.0","cxx-std":"17","deps":[{"name":"openssl","req":"^3","optional":true}],"features":{"tls":["dep:openssl"]},"sha256":"…","yanked":false,"v":2}
```

```json
{"name":"greet","vers":"1.0.0","cxx-std":"11","build-deps":[{"name":"schemac","req":"^1.4"}],"sha256":"…","yanked":false,"v":3}
```

```json
{"name":"net","vers":"1.0.0","cxx-std":"17","deps":[{"name":"epoll","req":"^1","target":"cfg(unix)"}],"sha256":"…","yanked":false,"v":4}
```

Clients ignore unknown keys. A dependency without `registry` is looked up in the registry where the entry was found. A `registry` is a name, not an address, with the rules of package names; a line with any other `registry` is invalid. A client looks it up in its own `config.toml`, so publisher and users must use the same name for the same registry. A client that does not know the name stops and says which index line asks for it. `fracht publish` writes `registry` for every dependency that does not come from the registry it publishes to.

## Archives

An archive is a gzip-compressed tar file, by convention named `{name}-{version}.fracht`. Paths are relative, and `Fracht.toml` is at the top level. No path appears twice, and no two paths differ only by case, such as `Fracht.toml` and `fracht.TOML` or `include/A.h` and `Include/b.h`: on a file system that ignores case, as on macOS and Windows, they would unpack to one file or directory. A file's mode only says whether it is executable: 0755 or 0644. The archive of a native package holds its sources. The archive of a recipe holds its `Fracht.toml` and top-level documents such as `LICENSE`.

Clients verify the archive against `sha256` before unpacking. They reject entries with absolute paths or `..`, entries that are neither files nor directories (links included), paths that appear twice or differ only by case, and archives that unpack to more than 512 MiB or hold more than 100000 entries, directories included. Unicode normalization, which macOS also ignores, is not compared. A file is made executable if any executable bit of its mode is set; nothing else of the mode is used. A checksum mismatch is an error, and so is a locked checksum that no longer agrees with the index.

## Publish API

Available only when `config.json` has `api`. Every API request needs a token.

```text
PUT {api}/api/v1/packages/{name}/{version}
Authorization: Bearer <token>
Content-Length: <size>

<archive bytes>
```

The server accepts only `Authorization: Bearer <token>`. Publishing to it does not work with `auth = "header:..."` or `basic`.

The server checks that the archive is valid, by the same rules as clients, that its `Fracht.toml` matches `{name}` and `{version}`, and that every dependency is a registry dependency. It stores the archive and appends a line to the package file.

| Status | Meaning |
|---|---|
| 201 | Published. |
| 400 | The archive or its manifest is invalid; the archive unpacks to more than four times the upload limit; the name or version in the URL is invalid or longer than 64 characters; the upload ended early. The body says why. |
| 401 | Missing or wrong token, with `WWW-Authenticate: Bearer`. Also the answer to every API request if the server has no token. |
| 405 | Wrong method. `Allow` names the right ones. |
| 409 | The version exists; versions are immutable. Or the package is new and its name differs from an existing package only by `-` and `_`. |
| 411 | No `Content-Length`. Chunked uploads are not supported. |
| 413 | The archive is larger than 64 MiB. |
| 503 | The server is taking in as many uploads as it can and none finished within 30 seconds. `Retry-After` says when to try again. |
| 500 | The server failed. Its log has the reason. |

```text
PUT    {api}/api/v1/packages/{name}/{version}/yank
DELETE {api}/api/v1/packages/{name}/{version}/yank
```

`PUT` sets `yanked`; `DELETE` clears it. Both need the token and answer 200 (`yanked <name> <version>` or `unyanked ...`), 401, or 404 if the package or version is not in the registry. The client treats 200, 201 and 204 as success and shows any other status with the server's text. Error bodies are plain text.

## Writing without the API

Without `api`, clients write the files themselves; see [direct-storage publishing]({{< relref "reference/registry-hosting.md#direct-storage-publishing" >}}). A line with `"yanked":true` may then be a claim of a publish that is still running or that stopped before its archive was uploaded. Clients treat it like any yanked version.

The host decides what is guaranteed. If it honors `If-Match` and `If-None-Match: *` on `PUT`, no write of the index file is lost. If it ignores them, as Artifactory does, a write can still be lost when two clients change the same index file within a fraction of a second. The publish API has neither problem: the server serializes writes.

## Server URLs

`fracht-registry` serves its data directory like this. `{index path}` is the package file path from the table above.

| Request | Answer |
|---|---|
| `GET /index/config.json` | `config.json` with `dl` set to `{base-url}/archives/{name}/{version}/{name}-{version}.fracht` and `api` to `{base-url}`. |
| `GET /index/{index path}` | The package file; 404 if the package does not exist. |
| `GET /archives/{name}/{version}/{name}-{version}.fracht` | The archive; 404 if it does not exist. |
| `PUT /api/v1/packages/{name}/{version}` | Publish. |
| `PUT`, `DELETE /api/v1/packages/{name}/{version}/yank` | Yank, unyank. |

The registry URL in `config.toml` is therefore `{base-url}/index/`. `HEAD` works like `GET`. Paths are matched exactly: a wrong layout, `..`, an encoded `/` or a file name that does not agree with the name and version is a 404. Reads need no token unless the server runs with `--require-token-for-reads`, which makes them answer 401 too. The token check comes before the path is looked at, so a client without a token learns nothing about what exists.

Other answers: 431 for a request line and headers larger than 16 KiB, 400 for a malformed request, 501 for `Transfer-Encoding`, 505 for anything but HTTP/1.0 and 1.1, and 503 with `Retry-After` when the server has too many connections open (see its [limits]({{< relref "reference/registry-server.md#limits" >}})). A request line and headers that take longer than 5 seconds to arrive get no answer; the connection is closed.

## Authentication

fracht sends one header, chosen by the registry's `auth` setting:

| `auth` | Header |
|---|---|
| `none` | none |
| `bearer` | `Authorization: Bearer <token>` |
| `basic` | `Authorization: Basic <base64 of username:password>`. The password may come from `token`. |
| `header:<Name>` | `<Name>: <token>`, such as `X-JFrog-Art-Api` |

The header goes with every request to the origin of the `index` URL, and not to a mirror or after a redirect to another origin. It goes only if the user named that origin for the registry's credentials. When a request is answered with 401 or 403, the error says whether credentials were sent: none because `auth` is not set or no token is known, none because the credentials are bound to another origin, none because the request went to another origin (through `dl`, a mirror or a redirect), or sent but not accepted. See [Configuration]({{< relref "reference/configuration.md" >}}).
