# The server as an image: built in one stage, run in a distroless one. It runs its init file with the values of the
# environment (README, "As a container"). DuckDB's extensions are in it, so a start downloads nothing.

FROM rust:1.100.1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked --bin glossdb

# installed with DuckDB's own shell, of the release the server is built on
FROM debian:bookworm-slim AS extensions
ARG TARGETARCH
ARG DUCKDB=v2.0.1
ARG EXTENSIONS="ducklake postgres httpfs"
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
 && curl -fsSL "https://github.com/duckdb/duckdb/releases/download/${DUCKDB}/duckdb-cli-linux-${TARGETARCH}.tar.gz" \
    | tar -xz -C /usr/local/bin
RUN for name in ${EXTENSIONS}; do duckdb -c "INSTALL ${name};" || exit 1; done

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/glossdb /usr/local/bin/glossdb
COPY --from=build /src/kits /kits
# where the engine looks for them by itself
COPY --from=extensions --chown=nonroot:nonroot /root/.duckdb /home/nonroot/.duckdb
COPY docs/init.sql /etc/glossdb/init.sql
ENV HOME=/home/nonroot GLOSSDB_ADDR=0.0.0.0:8080 GLOSSDB_INIT=/etc/glossdb/init.sql
WORKDIR /home/nonroot
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/glossdb"]
