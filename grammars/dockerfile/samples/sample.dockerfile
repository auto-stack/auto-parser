# Multi-stage build image
FROM rust:1.85-alpine AS builder
ARG APP_NAME=demo
ENV CARGO_TERM_COLOR=always
WORKDIR /app
COPY --from=builder /src /app
RUN cargo build \
    --release

FROM alpine:3.20 AS runtime
LABEL org.opencontainers.image.title="demo"
ENV APP_BIN=/usr/local/bin/demo
COPY --from=builder /app/target/release/demo ${APP_BIN}
EXPOSE 8080
USER 1000
ENTRYPOINT ["/usr/local/bin/demo"]
CMD ["--port", "8080"]
