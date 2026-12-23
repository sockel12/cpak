---
title: Offline builds
weight: 80
summary: fetch, vendor, --offline and mirrors.
---
This page covers building without network access: prefetching, vendoring, the offline mode and mirrors.

## Fetch

```console
$ fracht fetch
     Fetched 4 packages; the build now works with --offline
$ fracht build --offline
```

`fracht fetch` resolves the dependencies and downloads all of them into `~/.fracht`. With `--offline`, fracht uses only the cached index files and archives, and fails on anything it would have to download. Setting `FRACHT_OFFLINE` to any non-empty value has the same effect on every command that has the option. A package with [`[conan]`]({{< relref "reference/manifest.md#conan" >}}) uses what Conan installed last; with `--offline`, fracht does not start Conan, and an install that is out of date is an error. `fracht fetch` brings it up to date.

## Vendor

```console
$ fracht vendor
    Vendored a 1.0.0
    Vendored b 1.0.0
note: builds now use vendor/ for these packages; commit it together with Fracht.lock
```

`fracht vendor` copies the sources of every dependency that comes from a registry, a URL or git into `vendor/<name>-<version>/`. Path dependencies and the built-in googletest are not copied. A build uses `vendor/` for a package when `Fracht.lock` records its version and the copy is still what `fracht vendor` copied there. Commit `vendor/` together with `Fracht.lock`, and run `fracht vendor` again after `fracht update` or `fracht add`: a build warns about every package that `vendor/` lacks or holds in another state, and takes it from its source. A copy of a git dependency that an older fracht vendored, from before fracht fetched submodules, lacks their files and still counts as what `fracht vendor` copied, so running it again keeps the copy: delete `vendor/<name>-<version>/` first. See [`fracht vendor`]({{< relref "commands/fracht-vendor.md" >}}) for what is checked.

With `vendor/` in place, a build needs no registry configuration and no network.

## Prepare another machine

To build on a machine without network access, prepare on a machine that has it:

1. Run `fracht vendor` in the package.
2. Copy the package, including `vendor/` and `Fracht.lock`, to the other machine.
3. Run `fracht build --offline` there.

Alternatively, run `fracht fetch` and copy `~/.fracht`.

## Mirrors

If the machine reaches the outside only through an internal copy, map URL prefixes to mirrors in `config.toml`:

```toml
[mirrors]
"https://github.com/" = "https://mirror.example.com/github/"
```

Registry credentials are not sent to a mirror on another host. To use a mirror of a private registry, configure the mirror as the registry's `index`. See [Configuration]({{< relref "reference/configuration.md" >}}).

## See also

- [Dependencies]({{< relref "guide/dependencies.md" >}})
- [`fracht fetch`]({{< relref "commands/fracht-fetch.md" >}}), [`fracht vendor`]({{< relref "commands/fracht-vendor.md" >}})
