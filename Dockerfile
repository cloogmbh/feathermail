# syntax=docker/dockerfile:1
FROM rust:1.100.1-alpine3.24 AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/feathermail /feathermail
RUN mkdir /data && chown 65534:65534 /data

FROM scratch
COPY --from=build /feathermail /feathermail
COPY --from=build --chown=65534:65534 /data /data
USER 65534:65534
ENV FEATHERMAIL_SMTP=0.0.0.0:1025 \
    FEATHERMAIL_HTTP=0.0.0.0:8025
EXPOSE 1025 8025
HEALTHCHECK --interval=10s --timeout=3s CMD ["/feathermail", "status"]
ENTRYPOINT ["/feathermail"]
CMD ["serve"]
