FROM rust:1-alpine AS dev
RUN apk add --no-cache musl-dev && rustup component add clippy rustfmt
WORKDIR /src

FROM dev AS build
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/eyeball /eyeball

FROM docker:29-cli
COPY --from=build /eyeball /eyeball
LABEL eyeball.enable=false
ENTRYPOINT ["/eyeball"]
CMD []
