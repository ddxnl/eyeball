+++
title = "Private registries"
description = "Pull from registries that need a login."
weight = 40
+++

eyeball reads registry credentials from a Docker `config.json`, the same file `docker login` writes. Mount it at `/config.json`:

```yaml
services:
  eyeball:
    image: ghcr.io/ddxnl/eyeball
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
      - /root/.docker/config.json:/config.json:ro
```

Use `--registry-auth` or `EYEBALL_REGISTRY_AUTH` to read it from another path. The file is read again on every check, so a new `docker login` takes effect without a restart.

## Which entry is used

The registry is the first part of the image name when it contains a dot or a colon, or is `localhost`. Everything else is Docker Hub.

| Image | Entry in `auths` |
|---|---|
| `ghcr.io/acme/web:2` | `ghcr.io` |
| `registry.example.com:5000/app` | `registry.example.com:5000` |
| `acme/web` | `https://index.docker.io/v1/` |

Entries written with an `https://` prefix are found too.

## Credential helpers

eyeball only understands the `auth` field, which holds the base64-encoded `user:password`. If `docker login` stores your password in a credential helper (`credsStore` or `credHelpers` in the file), write a separate file for eyeball:

```sh
printf '{"auths":{"ghcr.io":{"auth":"%s"}}}' \
  "$(printf 'user:token' | base64)" > eyeball-config.json
chmod 600 eyeball-config.json
```

Use a token that can only read packages.

## Base images in builds

When eyeball [rebuilds a service](@/building.md), Docker Compose pulls the `FROM` images with the same file. eyeball points Compose at the directory that holds it, so the file has to be named `config.json`.
