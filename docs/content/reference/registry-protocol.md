---
title: Registry protocol
weight: 40
---
A cpak registry is a set of files reachable over HTTP(S), `file://` or as
a directory path. Reading needs nothing but static file hosting, so a registry
can live in a JFrog Artifactory generic repository, a git repository served as
raw files, a web server directory or a local folder. Publishing through an
API is optional and only the `cpak-registry` server offers it. A registry
without the API can also be written to directly
([Direct-storage publishing](#direct-storage-publishing)).

This page describes what the client (`cpak`) requests and what the server
(`cpak-registry`) answers.

## Index

The index root is the `index` URL or directory configured for the registry.
cpak adds a trailing `/` if it is missing. A request for a file below it is a
`GET` (or a file read). A missing file (HTTP 404 or 410, or no such file)
means the package does not exist; any other failing status is an error.

### config.json

The file `config.json` at the index root:

```json
{
  "dl": "https://example.com/archives/{name}/{version}/{name}-{version}.cpak",
  "api": "https://example.com"
}
```

| Key | Meaning |
|---|---|
| `dl` | Required. Download URL template. `{name}`, `{version}` and `{sha256}` are replaced (`{sha256}` by the 64 hexadecimal digits from the index). It may point to a different origin than the index; requests there are sent without credentials. |
| `api` | Base URL of the publish API, without a trailing slash (cpak removes one). Leave it out for a static registry. |

A `dl` that has no `://` and does not start with `/` is relative: it is
joined to the index root. `"dl": "archives/{name}-{version}.cpak"` in a
registry at `/srv/registry` names `/srv/registry/archives/...`. Any other `dl`
is used as it is: a full URL, or an absolute file path. For an HTTP registry,
use a full URL.

cpak keeps a copy of `config.json` and uses it when offline. Keys that cpak
does not know are ignored.

### Package files

Each package has one file below the index root. Its path depends on the
length of the name, so no directory grows without bound:

| Name length | Path | Example |
|---|---|---|
| 1 | `1/{name}` | `1/a` |
| 2 | `2/{name}` | `2/ab` |
| 3 | `3/{first letter}/{name}` | `3/f/fmt` |
| 4 or more | `{letters 1-2}/{letters 3-4}/{name}` | `sp/dl/spdlog` |

The file holds one JSON object per line, one line per published version, in
any order. Blank lines are ignored. A line that is not valid makes the whole
file an error that names the line.

```json
{"name":"spdlog","vers":"1.14.1","cxx-std":"11","deps":[{"name":"fmt","req":"^10"}],"sha256":"…","yanked":false}
```

| Key | Meaning |
|---|---|
| `name` | Package name: lowercase letters, digits, `-`, `_`; starts with a letter; at most 64 characters. |
| `vers` | Version, SemVer 2.0. |
| `cxx-std` | Oldest C++ standard the version compiles with: `98`, `11`, `14`, `17`, `20`, `23` or `26`. |
| `deps` | Dependencies (optional, default none). Each has `name`, `req` (a version requirement in Cargo syntax) and optionally `registry`, the configured name of another registry. Development dependencies are not listed. |
| `sha256` | SHA-256 of the archive, 64 lowercase hex digits. |
| `yanked` | `true` hides the version from new resolutions; lockfiles that already name it keep working. Optional, default `false`. |

Clients ignore keys they do not know. A dependency without `registry` is
looked up in the registry the entry itself was found in.

## Archives

An archive is a gzip-compressed tar file, by convention named
`{name}-{version}.cpak`. Paths inside are relative, and `Cpak.toml` sits at the
top level. The archive of a native package holds its sources. The archive of a
recipe holds only `Cpak.toml` (with a `[source]` table naming the upstream
download) and top-level documents such as `LICENSE`. There are no patches.

Clients verify the archive against `sha256` from the index before unpacking
and reject entries with absolute paths or `..` components, entries that are
neither files nor directories (links among them), and archives that unpack to
more than 512 MiB. A checksum mismatch is an error: "the download is damaged
or the archive was replaced". A locked checksum that no longer agrees with the
index is an error as well.

## Publish API

Offered only when `config.json` has `api`. All API requests need a token.

```
PUT {api}/api/v1/packages/{name}/{version}
Authorization: Bearer <token>
Content-Length: <size>

<archive bytes>
```

The client sends the credentials of the registry's `auth` setting. The server
accepts only `Authorization: Bearer <token>` (the scheme name is case
insensitive); with `auth = "header:..."` or `basic`, publishing to the server
does not work.

The server checks that the archive is valid, that its `Cpak.toml` matches
`{name}` and `{version}`, and that every dependency is a registry dependency.
It stores the archive and appends a line to the package file. Two versions
that differ only in build metadata (`1.0.0+a`, `1.0.0+b`), or in the case of
the pre-release tag, count as the same version.

| Status | Meaning |
|---|---|
| 201 | Published. |
| 400 | The archive or its manifest is invalid; the name or version in the URL is invalid or longer than 64 characters; the upload ended early. The body says why. |
| 401 | Missing or wrong token. The answer has `WWW-Authenticate: Bearer`. Also the answer to every API request if the server has no token. |
| 405 | Wrong method; `Allow` names the right ones. |
| 409 | This version already exists. Versions are immutable. |
| 411 | No `Content-Length`. Chunked uploads are not supported. |
| 413 | The archive is larger than the limit (64 MiB). |
| 500 | The server failed; its log has the reason. |

```
PUT    {api}/api/v1/packages/{name}/{version}/yank
DELETE {api}/api/v1/packages/{name}/{version}/yank
```

set and clear `yanked`. Both need the token and answer 200 (body
`yanked <name> <version>` or `unyanked ...`), 401, or 404 if the package or
version is not in the registry. The client treats 200, 201 and 204 as
success and shows any other status with the server's text.

Error bodies are plain text.

## The server's URL layout

`cpak-registry` serves its data directory under these paths. `{index path}`
is the package file path from the table above.

| Request | Answer |
|---|---|
| `GET /index/config.json` | The `config.json` of the server, with `dl` set to `{base-url}/archives/{name}/{version}/{name}-{version}.cpak` and `api` to `{base-url}` |
| `GET /index/{index path}` | The package file; 404 if the package is not there |
| `GET /archives/{name}/{version}/{name}-{version}.cpak` | The archive; 404 if it is not there |
| `PUT /api/v1/packages/{name}/{version}` | Publish |
| `PUT`, `DELETE /api/v1/packages/{name}/{version}/yank` | Yank, un-yank |

So the registry URL in `config.toml` is `{base-url}/index/`. `HEAD` works like
`GET`. Paths are matched exactly (a path with a wrong layout, `..`, an encoded
`/` or a file name that does not agree with the name and version is a 404).
Reads need no token unless the server runs with `--require-token-for-reads`;
then they answer 401 as well. Whether a token is needed is decided before the
path is looked at, so a client without a token learns nothing about what
exists. Everything below `/api` needs a token.

Other answers: 431 (request line and headers larger than 16 KiB), 400
(malformed request), 501 (`Transfer-Encoding`), 505 (not HTTP/1.0 or 1.1).

## Direct-storage publishing

If `config.json` has no `api`, `cpak publish` treats the registry as storage:

1. `GET` the package file; if the version is already listed, stop with
   status 409 (a message of the client; no request is made).
2. `PUT {dl for this version}` with the archive bytes. For a directory
   registry the file is written; the `dl` template must be a path or URL the
   client can write to.
3. `PUT {index root}/{index path}` with the complete new package file, all
   versions, one line each.

`cpak yank` on such a registry reads the package file and writes it back with
`yanked` changed. A host that accepts `PUT` and lets an existing file be
replaced is enough. Nothing makes the three steps atomic or guards against
two publishers at once: whoever writes the package file last wins.

## Authentication

A registry may require credentials for reading, publishing or both. cpak
sends one header, chosen by the registry's `auth` setting
([Configuring registries]({{< relref "registries/configuration.md" >}})):

| `auth` | Header |
|---|---|
| `none` (default) | none |
| `bearer` | `Authorization: Bearer <token>` |
| `basic` | `Authorization: Basic <base64 of username:password>`; the password may come from `token` |
| `header:<Name>` | `<Name>: <token>`, e.g. `header:X-JFrog-Art-Api` |

The header is sent with every request to the origin (scheme, host and port)
of the `index` URL, and not after a redirect to another origin. Requests to a
`dl` or `api` on another origin go without it.
