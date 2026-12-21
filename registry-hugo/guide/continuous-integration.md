# Continuous integration

> The commands a CI job runs.

This page lists the commands a CI job runs for a fracht package. Commit `Fracht.lock` so every job builds the same versions.

```console
$ fracht doctor
$ fracht build --locked
$ fracht test --locked
$ fracht fmt --check
$ fracht tidy --locked
```

| Command | Purpose |
|---|---|
| `fracht doctor` | Prints the compiler and tools. Exits with 1 if the compiler, the package's `cxx-std` or `c-std` or a `[tools]` requirement is not met. |
| `fracht build --locked` | Fails if `Fracht.lock` is out of date. |
| `fracht test --locked` | Runs the tests. Fails if a test program fails. |
| `fracht fmt --check` | Fails if a file needs formatting. |
| `fracht tidy --locked` | Fails if clang-tidy reports an error. Warnings alone end with 0; see below. |

Pin the tool versions in `[tools]` so a new clang release does not change results.

```toml
[tools]
clang-format = ">=18, <19"
clang-tidy = ">=18, <19"
```

clang-tidy's findings are warnings unless the package's `.clang-tidy` makes them errors, so `fracht tidy` fails a job on findings only with this line in `.clang-tidy`:

```yaml
WarningsAsErrors: '*'
```

On a machine that cannot reach the registry, use [`--offline` and `vendor/`](https://sockel12.github.io/fracht/guide/offline.md). For registry credentials in CI, set `FRACHT_REGISTRY_<NAME>_TOKEN`, and if only the package's `.fracht/config.toml` defines the registry, also `FRACHT_REGISTRY_<NAME>_INDEX` to its index; see [Configuration](https://sockel12.github.io/fracht/reference/configuration.md).

## See also

- [Formatting and linting](https://sockel12.github.io/fracht/guide/formatting-and-linting.md)
- [Environment variables](https://sockel12.github.io/fracht/reference/environment-variables.md)
