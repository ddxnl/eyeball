+++
title = "Services built from source"
description = "Rebuild services that have a build section in Docker Compose."
weight = 35
+++

A Compose service with a `build:` section has no registry to pull from. eyeball rebuilds it instead and updates the container when the result changes. Mount the project directory into eyeball at the same path it has on the host:

```yaml
services:
  eyeball:
    image: ghcr.io/ddxnl/eyeball
    restart: unless-stopped
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
      - /srv/shop:/srv/shop:ro
    environment:
      EYEBALL_LABEL_ENABLE: "true"
      EYEBALL_SCHEDULE: "0 4 * * *"

  web:
    build: .
    restart: unless-stopped
    labels:
      eyeball.enable: "true"
```

The path has to match, because Compose records the host path of each project and eyeball runs Compose with it. A read-only mount is enough. To watch several projects, mount each of them, or a common parent such as `/srv:/srv:ro`.

## When eyeball builds

eyeball builds a service when both of these hold:

- the container was created by Docker Compose and its project directory is visible inside eyeball, and
- the service has a `build:` section in the Compose files the project was started with.

Otherwise it pulls the image as usual. A service with both `build:` and a registry `image:`, which CI builds and pushes, keeps being pulled as long as eyeball does not see its directory.

If an image was built by Compose and its directory is not mounted, the pull fails and the error names the directory to mount.

## What a check does

1. Run `docker compose build --pull <service>` in the project directory. `--pull` fetches newer versions of the `FROM` images, and the build cache keeps unchanged steps fast.
2. Compare the result with the image the container runs. Docker gives every build a new ID even when nothing changed, so eyeball compares content instead: layers, configuration and creation time. If they are the same, the tag is pointed back at the running image and the container is left alone.
3. If the content changed, replace the container as for any other update, with the same health checks, rollback and [zero-downtime](@/zero-downtime.md) option.

A new base image, a changed Dockerfile or a changed file in the build context leads to an update. eyeball builds the directory as it is and does not fetch code. To deploy from Git, update the directory yourself, for example with `git pull` from cron, and the next check picks up the change.

## The eyeball tag

Rebuilding a tag makes Docker forget the image it pointed to, and eyeball needs that image to tell which settings came from it and to roll back. Before building, eyeball tags the running image as `<image>:eyeball-<id>`, for example `shop-web:eyeball-708acdebc4b6`.

The tag is removed at the end of the check once no container uses the image. It stays while an update is only reported, after a rollback, and until every replica of the service has been updated.

## Monitor-only

With `--monitor-only` or `eyeball.monitor-only=true`, eyeball still builds the image, because that is the only way to know whether it changed, and logs `update available`. The container is not touched. The new image carries the service's tag, so a later `docker compose up -d` uses it.

## Variables and credentials

Compose reads the `.env` file in the project directory, but it does not see the variables of the shell that started the project. Keep the variables the Compose file needs in `.env`.

`FROM` images in private registries are pulled with the same `config.json` as other images. See [private registries](@/private-registries.md).
