# eyeball

eyeball keeps running Docker containers on fresh images. When a container's tag points to a newer image in the registry, eyeball pulls it and recreates the container with the same settings. If the new container fails to start or turns unhealthy, the old one is put back. Services that Docker Compose builds from source are rebuilt instead of pulled. Services behind a reverse proxy can be updated with zero downtime.

It is a small Rust binary on top of the official Docker CLI image, which brings Docker Compose for rebuilding services: about 60 MB to download.

## Quick start

```yaml
services:
  eyeball:
    image: ghcr.io/ddxnl/eyeball
    restart: unless-stopped
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
    environment:
      EYEBALL_LABEL_ENABLE: "true"
      EYEBALL_SCHEDULE: "0 4 * * *"
      EYEBALL_CLEANUP: "true"

  web:
    image: ghcr.io/acme/web:2
    labels:
      eyeball.enable: "true"
```

See what would be updated without changing anything:

```sh
docker run --rm -v /var/run/docker.sock:/var/run/docker.sock \
  ghcr.io/ddxnl/eyeball --run-once --monitor-only
```

## Documentation

The full documentation is in [`docs/content`](docs/content) and published as a website built from it. It covers configuration, how updates work, zero-downtime updates, services built from source, the deploy webhook for CI, private registries and limitations.

[AGENTS.md](AGENTS.md) has step-by-step setup instructions for AI coding agents: which service to add to `compose.yaml`, which labels each kind of service needs, how to set up the deploy webhook and how to verify the result. Point your agent at it when it adds eyeball to an application.

## Development

Everything builds in Docker for `linux/amd64`; see [docs/content/development.md](docs/content/development.md). [AGENTS.md](AGENTS.md) also holds the conventions for changing eyeball itself, for people and AI coding agents alike.

```sh
docker build --platform linux/amd64 --target dev -t eyeball-dev .
docker run --rm --platform linux/amd64 -v "$PWD":/src eyeball-dev cargo test
```

## License

[MIT](LICENSE)
