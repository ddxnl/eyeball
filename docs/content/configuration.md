+++
title = "Configuration"
description = "Flags, environment variables and container labels."
weight = 10
+++

Every option can be set as a flag or as an environment variable. Flags win when both are present. Boolean variables accept `true` or `false`.

## Options

| Flag | Environment variable | Default | What it does |
|---|---|---|---|
| `--interval <s>` | `EYEBALL_INTERVAL` | `86400` | Seconds between checks. The first check runs at startup. |
| `--schedule <cron>` | `EYEBALL_SCHEDULE` | | Cron expression for checks, such as `0 4 * * *`. Replaces the interval. |
| `--run-once` | `EYEBALL_RUN_ONCE` | `false` | Check once and exit. |
| `--label-enable` | `EYEBALL_LABEL_ENABLE` | `false` | Only watch containers labelled `eyeball.enable=true`. |
| `--monitor-only` | `EYEBALL_MONITOR_ONLY` | `false` | Log available updates without applying them. |
| `--cleanup` | `EYEBALL_CLEANUP` | `false` | Remove the old image after a successful update. |
| `--stop-timeout <s>` | `EYEBALL_STOP_TIMEOUT` | `10` | Seconds a container gets to stop before it is killed. |
| `--health-timeout <s>` | `EYEBALL_HEALTH_TIMEOUT` | `60` | Seconds a new container gets to become healthy. |
| `--overlap <s>` | `EYEBALL_OVERLAP` | `5` | Seconds both containers serve traffic during a zero-downtime update. |
| `--listen <addr>` | `EYEBALL_LISTEN` | | Address for the [deploy webhook](@/webhook.md), such as `0.0.0.0:8080`. Needs `--token` and cannot be combined with `--run-once`. |
| `--token <password>` | `EYEBALL_TOKEN` | | Password the webhook expects as a bearer token, at least 16 characters. |
| `--registry-auth <path>` | `EYEBALL_REGISTRY_AUTH` | `/config.json` | Docker `config.json` with registry credentials, also used for base images in builds. Ignored if missing. |
| `[NAMES]...` | | all | Only watch containers with these names. |

eyeball talks to the Docker socket at `/var/run/docker.sock`. Set `DOCKER_HOST` to use another socket or a plain TCP endpoint.

## Labels

Labels go on the containers you want to control, not on eyeball.

| Label | Effect |
|---|---|
| `eyeball.enable=true` | Watch this container when `--label-enable` is set. |
| `eyeball.enable=false` | Never touch this container. |
| `eyeball.monitor-only=true` | Log updates for this container but do not apply them. |
| `eyeball.zero-downtime=true` | Start the new container before stopping the old one. See [zero-downtime updates](@/zero-downtime.md). |

The eyeball image carries `eyeball.enable=false`, so it never tries to update itself.

## Schedules and time zones

`--schedule` takes a standard five-field cron expression (minute, hour, day of month, month, day of week). A sixth leading field for seconds is accepted too. A few examples:

| Expression | Runs |
|---|---|
| `0 4 * * *` | every day at 04:00 |
| `*/15 * * * *` | every 15 minutes |
| `0 3 * * 1` | Mondays at 03:00 |

With a schedule, eyeball waits for the next match before the first check. Times are in UTC unless the container can read a local time zone. Mount the host's zone file to use it:

```yaml
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
      - /etc/localtime:/etc/localtime:ro
```

## Logs and exit codes

eyeball writes one line per event:

```
web: updated ghcr.io/acme/web:2 1f0c9a3b7d2e -> 8b41e6c0a9f3
api: update available for ghcr.io/acme/api:latest (c2d17a9e4b05)
worker: new container is unhealthy
```

With the [deploy webhook](@/webhook.md) enabled, eyeball also logs each request:

```
webhook listening on 0.0.0.0:8080
webhook: update requested for shop-web-1
webhook: rejected request from 172.18.0.1:51234 (401)
```

With `--run-once` the exit code is `0` when every check and update succeeded and `1` when any of them failed, which makes it usable from CI or cron.
