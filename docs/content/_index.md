+++
title = "eyeball"
sort_by = "weight"
+++

eyeball watches the containers on a Docker host. When the registry has a newer image for a container's tag, eyeball pulls it and recreates the container with the same settings: environment, volumes, networks, ports, labels and restart policy. If the new container does not start or turns unhealthy, the old one is put back. Services that Docker Compose builds from source are rebuilt instead of pulled.

It is a small Rust binary on top of the official Docker CLI image, which brings Docker Compose for rebuilding services: about 60 MB to download, configured with flags or environment variables.

## Quick start

Watch every running container and check once a day:

```sh
docker run -d --name eyeball --restart unless-stopped \
  -v /var/run/docker.sock:/var/run/docker.sock \
  ghcr.io/ddxnl/eyeball
```

Most setups are better off choosing containers one by one. With Docker Compose:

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
    restart: unless-stopped
    labels:
      eyeball.enable: "true"
```

To see what would change without touching anything:

```sh
docker run --rm -v /var/run/docker.sock:/var/run/docker.sock \
  ghcr.io/ddxnl/eyeball --run-once --monitor-only
```

## Where to go next

- [Configuration](@/configuration.md) lists every flag, environment variable and label.
- [How it works](@/how-it-works.md) explains what is kept, what is refreshed and when an update is rolled back.
- [Zero-downtime updates](@/zero-downtime.md) start the new container next to the old one behind a reverse proxy.
- [Services built from source](@/building.md) are rebuilt with Docker Compose instead of pulled.
- [Deploy webhook](@/webhook.md) lets CI trigger a check, rebuild and update with a password-protected HTTP request, with nginx and GitHub Actions examples.
- [Private registries](@/private-registries.md) shows how to pass credentials.
- [Limitations](@/limitations.md) covers the cases eyeball leaves alone.

If an AI coding agent is setting up your stack, point it at [AGENTS.md](https://github.com/ddxnl/eyeball/blob/main/AGENTS.md). It describes how to add eyeball to an application and which labels to use.
