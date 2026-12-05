+++
title = "Deploy webhook"
description = "Trigger a check, rebuild and update from CI with a password-protected HTTP request."
weight = 37
+++

With `--listen` and `--token` set, eyeball answers `POST /update` by running a check straight away. It does exactly what a scheduled check does: pulls the image, rebuilds services that have a `build:` section, recreates containers whose image changed and rolls back the ones that do not become healthy. Labels such as `eyeball.monitor-only` and `eyeball.zero-downtime` apply as usual.

Use it to deploy the moment your CI has finished instead of waiting for the next scheduled check. The schedule keeps running next to the webhook as a fallback.

## Enable it

Add the address to listen on and a password to the eyeball service, and publish the port on the loopback interface only:

```yaml
services:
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

Generate the password once and keep it in a `.env` file next to `compose.yaml`, which Compose reads automatically. Do not commit that file.

```sh
echo "EYEBALL_TOKEN=$(openssl rand -hex 32)" >> .env
```

The password must be at least 16 characters. eyeball refuses to start with `--listen` and no `--token`, and `--listen` cannot be combined with `--run-once`.

## Requests

| Request | What it does |
|---|---|
| `POST /update` | Checks every container eyeball watches. |
| `POST /update/<container>` | Checks only that container. Use the name `docker ps` shows, which for Compose is `<project>-<service>-1`. |

Send the password as a bearer token:

```sh
curl --fail-with-body -X POST \
  -H "Authorization: Bearer $EYEBALL_TOKEN" \
  http://127.0.0.1:8080/update/shop-web-1
```

eyeball answers once the check has finished, so the request takes as long as the pull, the build and the health check do.

| Status | Meaning |
|---|---|
| `200` | The check finished and every update succeeded, or there was nothing to update. |
| `500` | At least one check or update failed. The reason is in the eyeball log. |
| `401` | The `Authorization` header is missing or the password is wrong. |
| `404` | The path is not `/update` or `/update/<container>`. |
| `405` | The method is not `POST`. |
| `400`, `413` | The request is malformed or larger than 1 KiB. |

Requests are handled one at a time. A request that arrives during a check waits for it to finish.

## Behind nginx

eyeball speaks plain HTTP, so put it behind the reverse proxy that already serves your application and let that terminate TLS. Add this to the application's existing `server` block, next to its other `location` blocks. It exposes `/hooks/eyeball/update` and `/hooks/eyeball/update/<container>` and forwards them to eyeball:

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

`limit_req` slows down anyone guessing passwords. Its zone has to be declared in the `http` block, for example in a file under `/etc/nginx/conf.d/`:

```nginx
limit_req_zone $binary_remote_addr zone=eyeball_hook:1m rate=6r/m;
```

`proxy_read_timeout` has to be longer than your slowest update. nginx forwards the `Authorization` header on its own. Check the configuration and reload:

```sh
nginx -t && nginx -s reload
```

## Deploy from GitHub Actions

Store the password as a repository secret named `EYEBALL_TOKEN`, under Settings, Secrets and variables, Actions. It is the same value as in the `.env` file on the server.

### Build in CI, pull on the server

The usual setup. The workflow builds the image, pushes it to a registry and then tells eyeball to pull it. The service on the server uses that image with a moving tag and carries the label `eyeball.enable: "true"`.

{% raw %}
```yaml
name: deploy

on:
  push:
    branches: [main]

jobs:
  deploy:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      packages: write
    steps:
      - uses: actions/checkout@v7
      - uses: docker/setup-buildx-action@v4
      - uses: docker/login-action@v4
        with:
          registry: ghcr.io
          username: ${{ github.actor }}
          password: ${{ secrets.GITHUB_TOKEN }}
      - uses: docker/build-push-action@v7
        with:
          context: .
          push: true
          tags: ghcr.io/${{ github.repository }}:2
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
{% endraw %}

The step fails when eyeball answers anything but `200`, so a deploy that was rolled back turns the workflow red.

### Build on the server

Instead of pushing an image, let the server build it, as described in [services built from source](@/building.md). eyeball does not fetch code itself, so the build context has to bring it. Give the service a `build:` section whose context is a Git URL, and every build fetches the current commit of the branch. Mount the Compose project directory into eyeball at the same path it has on the host. eyeball then runs `docker compose build --pull` for the service and replaces the container if the result differs from what is running.

If the context is a local directory instead, update that directory before sending the request.

```yaml
services:
  eyeball:
    image: ghcr.io/ddxnl/eyeball
    restart: unless-stopped
    ports:
      - "127.0.0.1:8080:8080"
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
      - /srv/shop:/srv/shop:ro
    environment:
      EYEBALL_LABEL_ENABLE: "true"
      EYEBALL_LISTEN: "0.0.0.0:8080"
      EYEBALL_TOKEN: ${EYEBALL_TOKEN}

  web:
    image: shop-web
    build: https://github.com/acme/shop.git#main
    labels:
      eyeball.enable: "true"
```

Here `/srv/shop` is the directory that holds this `compose.yaml`. Building from a private repository needs credentials that BuildKit can use, which this page does not cover.

The workflow only has to send the request:

{% raw %}
```yaml
name: deploy

on:
  push:
    branches: [main]

jobs:
  deploy:
    runs-on: ubuntu-latest
    steps:
      - name: Build and update the service
        env:
          EYEBALL_URL: https://example.com/hooks/eyeball/update/shop-web-1
          EYEBALL_TOKEN: ${{ secrets.EYEBALL_TOKEN }}
        run: |
          curl --fail-with-body --silent --show-error --max-time 900 \
            --request POST \
            --header "Authorization: Bearer $EYEBALL_TOKEN" \
            "$EYEBALL_URL"
```
{% endraw %}

## Keeping it safe

- Publish the port on `127.0.0.1` or on a private network, never on a public address. Everything outside goes through the reverse proxy with TLS.
- Anyone who has the password can make eyeball check and update your containers, but not do anything else. They cannot choose an image or a container to start.
- Keep the password in a secret store and in `.env`, not in `compose.yaml`. Pass it to `curl` through an environment variable, as above, so it never appears in the workflow script.
- To rotate it, change `EYEBALL_TOKEN` in `.env` and in the repository secret, then run `docker compose up -d eyeball`.

## Troubleshooting

| Symptom | Check |
|---|---|
| `401` | The secret differs from `EYEBALL_TOKEN` on the server, or the proxy drops the `Authorization` header. |
| Your application answers instead of eyeball | The URL does not match the `location` pattern, so nginx handed the request to the application. The container name may only contain letters, digits, `_`, `.` and `-`. |
| `404` from eyeball | The proxy forwarded a path other than `/update` or `/update/<container>`. |
| `403` from nginx | The method is not `POST`. |
| `429` from nginx | More than six requests a minute, plus a burst of five, came from one address. |
| `413` from nginx | The request has a body larger than 1 KiB. |
| `502` from nginx | eyeball is not running or not listening on `127.0.0.1:8080`. |
| `504` from nginx | The update takes longer than `proxy_read_timeout`. Raise it. |
| `500` | Read the log with `docker logs eyeball`. A rollback, a failed pull and a failed build all end up here. |
| `200` but nothing changed | The name in the URL matched no watched container, or the image did not change. Names that match nothing are not an error. |
