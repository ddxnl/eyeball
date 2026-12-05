# AGENTS.md

Guidance for AI coding agents. The first part covers adding eyeball to an application you are building. The second part covers changing eyeball itself.

## What eyeball does

eyeball runs as a container next to an application's services. It periodically pulls the image tag each watched container was created from, or rebuilds it with Docker Compose when the service has a `build:` section. When the tag points to a new image, it recreates the container with the same configuration, waits for it to be healthy and rolls back if it is not. It needs the Docker socket, and for services it builds, their project directory.

Image: `ghcr.io/ddxnl/eyeball` (linux/amd64).

## Adding eyeball to an application

Add this service to the application's `compose.yaml`. Always use `EYEBALL_LABEL_ENABLE`, so only services you label are touched:

```yaml
  eyeball:
    image: ghcr.io/ddxnl/eyeball
    restart: unless-stopped
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
    environment:
      EYEBALL_LABEL_ENABLE: "true"
      EYEBALL_SCHEDULE: "0 4 * * *"
      EYEBALL_CLEANUP: "true"
```

Then label each service according to these rules:

| Service | Labels |
|---|---|
| Stateless app or API on a moving tag (`:2`, `:stable`, `:latest`) | `eyeball.enable: "true"` |
| Same, behind Traefik or another label-based proxy, without `ports:` | add `eyeball.zero-downtime: "true"` |
| Database, queue, cache with persistent data | none, or `eyeball.enable: "true"` plus `eyeball.monitor-only: "true"` to only log updates |
| Image pinned by digest (`@sha256:`) | none; eyeball skips it |
| Service built from source with `build:` | `eyeball.enable: "true"`, and mount the project directory into eyeball at the same path, e.g. `/srv/app:/srv/app:ro` |

Rules that keep updates safe:

- Tag images by major version (`postgres:17`, `ghcr.io/acme/web:2`), not `latest`, unless the project ships `latest` deliberately.
- Give every watched service a `healthcheck`. eyeball rolls back when the new container is unhealthy, and without one it only checks that the container is still running after a second.
- Write label values as strings: `"true"`, not `true`.
- Zero-downtime needs: no fixed host ports, a reverse proxy that discovers containers by labels, a healthcheck, an app that handles `SIGTERM` gracefully, and a stateless service. With Traefik, add the retry middleware:

```yaml
    labels:
      eyeball.enable: "true"
      eyeball.zero-downtime: "true"
      traefik.enable: "true"
      traefik.http.routers.web.rule: Host(`example.com`)
      traefik.http.routers.web.middlewares: web-retry
      traefik.http.middlewares.web-retry.retry.attempts: "3"
      traefik.http.services.web.loadbalancer.server.port: "8080"
```

- For services with `build:`, eyeball runs `docker compose build --pull` on every check and updates the container only when the image content changed. It builds the directory as it is and does not fetch code, and it sees the project's `.env` but not shell variables.
- For a private registry, mount a Docker `config.json` with an `auths` entry at `/config.json:ro`. Credential helpers are not supported.
- For deploys from CI, use the deploy webhook described below. Without HTTP access to the host, either set `EYEBALL_INTERVAL` to a short value or run `docker run --rm -v /var/run/docker.sock:/var/run/docker.sock ghcr.io/ddxnl/eyeball --run-once <service-container-name>` on the host after pushing. Exit code 0 means every update succeeded.

## Deploying from CI with the webhook

Add this only when the user wants CI to trigger deploys. With `EYEBALL_LISTEN` and `EYEBALL_TOKEN` set, eyeball answers `POST /update` (all watched containers) and `POST /update/<container-name>` with an immediate check, rebuild and update, exactly as a scheduled check would. It replies `200` when every update succeeded and `500` otherwise, after the check has finished. Scheduled checks keep running.

Rules:

- Publish the port on loopback only (`127.0.0.1:8080:8080`). eyeball speaks plain HTTP; nginx or another reverse proxy terminates TLS.
- Generate the password with `openssl rand -hex 32` (at least 16 characters). Put it in `.env` as `EYEBALL_TOKEN`, reference it as `${EYEBALL_TOKEN}`, and store the same value as the CI secret `EYEBALL_TOKEN`. Never write it into `compose.yaml` or commit it.
- `<container-name>` is the name `docker ps` shows, `<project>-<service>-1` for Compose, and may contain only letters, digits, `_`, `.` and `-`.
- A service built on the server needs a `build:` section with a Git URL context (`build: https://github.com/acme/shop.git#main`), so each build fetches the current commit, and its project directory mounted into eyeball at the same path as on the host.
- The proxy's `proxy_read_timeout` and the CI request's `--max-time` must exceed the slowest update.

eyeball service:

```yaml
  eyeball:
    image: ghcr.io/ddxnl/eyeball
    restart: unless-stopped
    ports:
      - "127.0.0.1:8080:8080"
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
    environment:
      EYEBALL_LABEL_ENABLE: "true"
      EYEBALL_SCHEDULE: "0 4 * * *"
      EYEBALL_LISTEN: "0.0.0.0:8080"
      EYEBALL_TOKEN: ${EYEBALL_TOKEN}
```

nginx, in the application's existing `server` block, plus the rate-limit zone in the `http` block (for example a file in `/etc/nginx/conf.d/`):

```nginx
location ~ ^/hooks/eyeball(?<target>/update(/[A-Za-z0-9_.-]+)?)$ {
    limit_except POST { deny all; }
    limit_req zone=eyeball_hook burst=5 nodelay;
    limit_req_status 429;
    client_max_body_size 1k;
    proxy_read_timeout 900s;
    proxy_pass http://127.0.0.1:8080$target;
}
```

```nginx
limit_req_zone $binary_remote_addr zone=eyeball_hook:1m rate=6r/m;
```

GitHub Actions step, after the job has pushed the image (or on its own for a service built on the server):

```yaml
      - name: Update the service
        env:
          EYEBALL_URL: https://example.com/hooks/eyeball/update/shop-web-1
          EYEBALL_TOKEN: ${{ secrets.EYEBALL_TOKEN }}
        run: |
          curl --fail-with-body --silent --show-error --max-time 600 \
            --request POST \
            --header "Authorization: Bearer $EYEBALL_TOKEN" \
            "$EYEBALL_URL"
```

The step fails on any status but `200`, so a rolled-back deploy turns the workflow red. The full workflows are in `docs/content/webhook.md`.

## Configuration reference

| Environment variable | Default | Meaning |
|---|---|---|
| `EYEBALL_INTERVAL` | `86400` | Seconds between checks |
| `EYEBALL_SCHEDULE` | | Cron expression; replaces the interval |
| `EYEBALL_RUN_ONCE` | `false` | Check once and exit |
| `EYEBALL_LABEL_ENABLE` | `false` | Only watch `eyeball.enable=true` |
| `EYEBALL_MONITOR_ONLY` | `false` | Log updates, never apply |
| `EYEBALL_CLEANUP` | `false` | Remove old images |
| `EYEBALL_STOP_TIMEOUT` | `10` | Seconds to stop a container |
| `EYEBALL_HEALTH_TIMEOUT` | `60` | Seconds for a new container to become healthy |
| `EYEBALL_OVERLAP` | `5` | Seconds both containers serve in a zero-downtime update |
| `EYEBALL_LISTEN` | | Address for the deploy webhook, for example `0.0.0.0:8080`; needs `EYEBALL_TOKEN` |
| `EYEBALL_TOKEN` | | Password the webhook expects as a Bearer token, at least 16 characters |
| `EYEBALL_REGISTRY_AUTH` | `/config.json` | Path to registry credentials |

Every variable has a matching flag, for example `--run-once`. Positional arguments restrict eyeball to the named containers.

## Verifying a setup

```sh
docker compose up -d
docker run --rm -v /var/run/docker.sock:/var/run/docker.sock ghcr.io/ddxnl/eyeball --run-once --monitor-only --label-enable
docker compose logs eyeball
```

The dry run prints `<container>: update available for <image>` for each labelled service with a newer image and nothing for the rest.

With the webhook enabled, check it from the host. `200` means the check finished and every update succeeded, `401` means the password is wrong:

```sh
curl -i -X POST -H "Authorization: Bearer $EYEBALL_TOKEN" http://127.0.0.1:8080/update/<container-name>
```

## Working on eyeball itself

- Build, test and lint only in Docker, for `linux/amd64`:

  ```sh
  docker build --platform linux/amd64 --target dev -t eyeball-dev .
  docker run --rm --platform linux/amd64 -v "$PWD":/src -v eyeball-cargo:/usr/local/cargo/registry -v eyeball-target:/src/target eyeball-dev sh -c 'cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test'
  docker build --platform linux/amd64 -t eyeball:dev .
  ```

- Code lives in `src/main.rs` (CLI, loop, selection), `src/update.rs` (pull, recreate, rollback, zero-downtime), `src/build.rs` (rebuilding Compose services), `src/hook.rs` (deploy webhook) and `src/auth.rs` (credentials).
- Keep it small. Add a dependency or an option only when a real use case needs it.
- No explanatory comments in code; names and structure should carry the meaning. Doc comments on CLI options are fine, they become `--help`.
- Name things in eyeball's own terms. Do not reference other container-update tools in code, docs or commits.
- Changes to behaviour need a unit test where the logic is pure, and a manual run against a local registry otherwise.
- Documentation is a Zola site in `docs/`. When behaviour or options change, update `docs/content`, `README.md` and this file together.
