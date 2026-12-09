# girfan in a container. The build stage also runs the tests: docker compose run --rm test
FROM rust:1.95-slim-trixie AS build
# pdftotext, which the tests of PDF statements use
RUN apt-get update && apt-get install -y --no-install-recommends poppler-utils && rm -rf /var/lib/apt/lists/*
WORKDIR /src
# the libraries first, in a layer of their own: a rebuild after a change to girfan skips them
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release --locked && rm -r src
COPY src ./src
RUN touch src/main.rs && cargo build --release --locked

FROM debian:trixie-slim
# pdftotext reads PDF statements
RUN apt-get update && apt-get install -y --no-install-recommends poppler-utils && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/girfan /usr/local/bin/girfan
# the data, encrypted, in the mounted folder: /data/girfan
ENV XDG_DATA_HOME=/data
WORKDIR /data
ENTRYPOINT ["girfan"]
CMD ["serve"]
