+++
title = "Zero-downtime updates"
description = "Start the new container before stopping the old one, behind a reverse proxy."
weight = 30
+++

A container labelled `eyeball.zero-downtime=true` is updated without a gap in service:

1. Start the new container next to the old one as `<name>-eyeball-new`, with the same networks, aliases and labels.
2. Wait until it is healthy. If it never gets there, remove it; the old container was never touched.
3. Keep both running for `--overlap` seconds (5 by default), so the reverse proxy can start sending traffic to the new one.
4. Stop the old container with its stop signal and `--stop-timeout`, then remove it.
5. Rename the new container to the original name.

While both run, a proxy that discovers containers by their labels, such as Traefik, balances requests across the two. Once the old container is gone, the proxy only sees the new one.

## Requirements

- **No fixed host ports.** Two containers cannot bind the same host port. Publish the service through the proxy instead of `ports:`. If the container has a fixed host port or a static IP address, eyeball logs a warning and falls back to a regular update.
- **A reverse proxy that follows Docker.** Traefik, Caddy with caddy-docker-proxy and nginx-proxy pick up containers from their labels or environment, and the copied labels make the new container part of the same service.
- **A healthcheck.** It is how eyeball and the proxy know the new container can take traffic.
- **A clean shutdown.** On `SIGTERM` the application should stop accepting connections and finish the requests it has. Staying up a few seconds after closing the listener gives the proxy time to notice.
- **A stateless service.** For a moment both versions run against the same volumes and databases. Never use this for a database or anything else that cannot run twice.

## Example with Traefik

The retry middleware resends a request that hits the old container while it shuts down.

```yaml
services:
  proxy:
    image: traefik:v3
    command:
      - --providers.docker=true
      - --providers.docker.exposedbydefault=false
      - --entrypoints.web.address=:80
    ports:
      - "80:80"
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock:ro

  web:
    image: ghcr.io/acme/web:2
    restart: unless-stopped
    healthcheck:
      test: ["CMD", "wget", "-qO-", "http://127.0.0.1:8080/health"]
      interval: 5s
      retries: 3
    labels:
      eyeball.enable: "true"
      eyeball.zero-downtime: "true"
      traefik.enable: "true"
      traefik.http.routers.web.rule: Host(`example.com`)
      traefik.http.routers.web.entrypoints: web
      traefik.http.routers.web.middlewares: web-retry
      traefik.http.middlewares.web-retry.retry.attempts: "3"
      traefik.http.services.web.loadbalancer.server.port: "8080"

  eyeball:
    image: ghcr.io/ddxnl/eyeball
    restart: unless-stopped
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
    environment:
      EYEBALL_LABEL_ENABLE: "true"
      EYEBALL_INTERVAL: "300"
      EYEBALL_CLEANUP: "true"
```

## Deploying from CI

eyeball is pull-based, so a new image goes live on the next check. Two ways to make that fast:

- Check often, for example `EYEBALL_INTERVAL=60`. Keep in mind that every check is a pull; with your own registry that costs little, with Docker Hub it counts against the rate limit.
- Trigger a single run after pushing the image:

```sh
ssh deploy@host docker run --rm \
  -v /var/run/docker.sock:/var/run/docker.sock \
  ghcr.io/ddxnl/eyeball --run-once web
```

The exit code tells the pipeline whether the rollout succeeded.
