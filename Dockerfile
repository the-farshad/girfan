# girfan in a container. The build stage also runs the tests: docker compose run --rm test
FROM rust:1.95-slim-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:trixie-slim
COPY --from=build /src/target/release/girfan /usr/local/bin/girfan
# the data, encrypted, in the mounted folder: /data/girfan
ENV XDG_DATA_HOME=/data
WORKDIR /data
ENTRYPOINT ["girfan"]
CMD ["web", "--no-browser"]
