# The server as an image: built in one stage, run in a distroless one, without a shell.
# What the engine downloads otherwise at a start is in the image: its extensions.

FROM rust:1.100.1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked --bin glossdb

# The engine's extensions, installed with the engine's own shell of the same release.
FROM debian:bookworm-slim AS extensions
ARG TARGETARCH
ARG DUCKDB=v2.0.1
ARG EXTENSIONS="ducklake httpfs aws azure postgres spatial"
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl unzip \
 && curl -fsSL -o /tmp/duckdb.zip \
      "https://github.com/duckdb/duckdb/releases/download/${DUCKDB}/duckdb_cli-linux-${TARGETARCH}.zip" \
 && unzip /tmp/duckdb.zip -d /usr/local/bin
RUN mkdir /extensions /secrets /lake \
 && for name in ${EXTENSIONS}; do \
      duckdb -c "SET extension_directories = ['/extensions']; INSTALL ${name};" || exit 1; \
    done

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/glossdb /usr/local/bin/glossdb
COPY --from=build /src/kits /kits
# read by the server, written by nobody: the extensions, and the folder a deployment mounts its secrets on
COPY --from=extensions --chown=root:root --chmod=555 /extensions /extensions
COPY --from=extensions --chown=root:root --chmod=555 /secrets /secrets
# the one folder the server writes to, where the lake is on this machine
COPY --from=extensions --chown=nonroot:nonroot /lake /lake
COPY docs/init.sql /etc/glossdb/init.sql
ENV GLOSSDB_INIT=/etc/glossdb/init.sql \
    GLOSSDB_ADDR=0.0.0.0:8080 \
    HOME=/lake
USER nonroot
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/glossdb"]
CMD ["--workspace", "/lake"]
