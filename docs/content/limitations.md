+++
title = "Limitations"
description = "What eyeball does not do."
weight = 50
+++

**Pinned images are not updated.** A container created from `app@sha256:…` or from an image ID has nothing to follow.

**Stopped containers are ignored.** So are containers started with `--rm`, because stopping one removes it before it can be replaced.

**Every check is a pull.** Pulling an unchanged image only fetches its manifest, but Docker Hub counts manifest requests against its rate limit. Daily checks are fine; checking every minute against Docker Hub is not.

**Shared network namespaces are not followed.** A container started with `network_mode: service:vpn` or `container:vpn` points at the old container's ID. After `vpn` is updated, those containers need to be recreated, for example with `docker compose up -d`.

**Credential helpers are not supported**, for pulls and for base images in builds. See [private registries](@/private-registries.md) for a workaround.

**TLS connections to the Docker API are not supported.** Use the local socket, or an SSH tunnel to a remote one.

**The webhook speaks plain HTTP.** Publish its port on the loopback interface and put a reverse proxy with TLS in front of it. See the [deploy webhook](@/webhook.md).

**The webhook handles one request at a time.** A request waits for the check in progress, and the next scheduled check waits for the request. A container name in `/update/<container>` that matches nothing is not an error: the request succeeds and does nothing.

**eyeball does not update itself.** Its image is labelled `eyeball.enable=false`. Update it like any other service you run by hand:

```sh
docker compose pull eyeball && docker compose up -d eyeball
```

**Images rebuilt outside eyeball.** If the tag of a running container is rebuilt by hand, for example with `docker compose build` without `up`, the containerd image store forgets the old image. eyeball then cannot tell which settings came from it and reports `No such image` instead of guessing. Recreate the container once with `docker compose up -d`. Builds that eyeball runs itself keep the old image; see [the eyeball tag](@/building.md#the-eyeball-tag).

**Builds use the project directory as it is.** eyeball does not fetch code. Uncommitted changes in the directory are built and deployed too.

**Shell variables do not reach builds.** Compose reads the project's `.env` file, not the environment of the shell that started the project.
