+++
title = "How it works"
description = "What eyeball checks, what it keeps and when it rolls back."
weight = 20
+++

## The check

On every check eyeball lists the running containers and skips the ones it should leave alone: those labelled `eyeball.enable=false`, those without `eyeball.enable=true` when `--label-enable` is set, and those not named on the command line when names are given.

For each remaining container it takes the image reference the container was created from, such as `ghcr.io/acme/web:2`, and pulls it for the same platform as the current image. Each reference is pulled once per check, however many containers use it. If the image ID behind the tag differs from the one the container runs, the container is updated.

Services with a `build:` section in Docker Compose are rebuilt instead of pulled when eyeball can see their project directory. See [services built from source](@/building.md).

## The update

By default eyeball replaces a container in place:

1. Stop the old container, giving it `--stop-timeout` seconds to exit.
2. Rename it to `<name>-eyeball-old`.
3. Create the new container under the original name and attach its networks.
4. Start it and wait until it is ready.
5. Remove the old container.

If step 3 or 4 fails, eyeball removes the new container, renames the old one back and starts it again. The failure is logged and the check moves on to the next container.

For services behind a reverse proxy, [zero-downtime updates](@/zero-downtime.md) start the new container first and stop the old one only once the new one is healthy.

## What is kept

The new container gets the configuration of the old one:

- environment variables, command, entrypoint, user and working directory set on the container
- bind mounts and named volumes
- anonymous volumes, which are reattached by name, so data in a `VOLUME` without `-v` survives
- networks, aliases, static IP addresses and links
- published ports, restart policy, resource limits, devices and capabilities
- labels, including the ones Docker Compose uses to recognise its containers

## What is refreshed

Settings that came from the old image are dropped, so the new image can bring its own. An environment variable, label, exposed port, volume, command or healthcheck that is identical to the old image's default is not copied. If the new image changes `PATH`, a version variable or its default command, the new container uses the new value. Anything you set yourself stays.

The container's hostname is reset too, unless you set one explicitly.

## Readiness and rollback

A new container counts as ready when:

- its image or container defines a `HEALTHCHECK` and the status reaches `healthy`, or
- there is no healthcheck and it is still running one second after it started.

If the container exits, reports `unhealthy` or is not healthy within `--health-timeout` seconds, the update is rolled back. Adding a healthcheck to your services makes rollbacks much more reliable.

## Old images

With `--cleanup`, eyeball removes the previous image after all updates in a check are done. An image that another container still uses stays where it is.
