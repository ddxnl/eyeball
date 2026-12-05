+++
title = "Development"
description = "Build, test and document eyeball using only Docker."
weight = 60
+++

Everything runs in containers, so the only tool you need is Docker. eyeball targets `linux/amd64`; on an Arm machine the commands below run under emulation.

## Code

The `dev` stage of the Dockerfile has the Rust toolchain with clippy and rustfmt. Build it once:

```sh
docker build --platform linux/amd64 --target dev -t eyeball-dev .
```

Then run cargo through it:

```sh
alias cargo-dev='docker run --rm --platform linux/amd64 -v "$PWD":/src \
  -v eyeball-cargo:/usr/local/cargo/registry -v eyeball-target:/src/target eyeball-dev cargo'

cargo-dev fmt
cargo-dev clippy --all-targets -- -D warnings
cargo-dev test
```

Build the release image and try it against your local Docker:

```sh
docker build --platform linux/amd64 -t eyeball:dev .
docker run --rm -v /var/run/docker.sock:/var/run/docker.sock eyeball:dev --run-once --monitor-only
```

## Layout

| Path | Contents |
|---|---|
| `src/main.rs` | command line, schedule loop, container selection |
| `src/update.rs` | pulling, recreating containers, rollback, zero-downtime |
| `src/auth.rs` | registry credentials |
| `src/hook.rs` | deploy webhook: HTTP parsing, password check, routing |
| `src/build.rs` | rebuilding Docker Compose services |
| `docs/` | this site, built with Zola |

## Documentation

The site is built with [Zola](https://www.getzola.org/). Preview it with live reload:

```sh
docker run --rm -v "$PWD/docs":/app -w /app -p 1111:1111 \
  ghcr.io/getzola/zola:v0.23.6 serve --interface 0.0.0.0 --base-url localhost
```

Then open <http://localhost:1111>. GitHub Pages serves it at <https://ddxnl.github.io/eyeball/>. `.github/workflows/docs.yml` builds the site on every pull request that touches `docs/` and deploys it when the change lands on `main`.

## Releases

Pushing a tag such as `v0.2.0` runs CI, then builds the `linux/amd64` image and publishes it to `ghcr.io/ddxnl/eyeball` with the tags `0.2.0`, `0.2` and `latest`.
