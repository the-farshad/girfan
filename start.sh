#!/bin/sh
# Builds and starts girfan in Docker, running as you, and keeps it running.
set -e
cd "$(dirname "$0")"
export GIRFAN_UID="${GIRFAN_UID:-$(id -u)}" GIRFAN_GID="${GIRFAN_GID:-$(id -g)}"
mkdir -p "${GIRFAN_DATA:-data}"
docker compose up -d --build
echo "girfan is running: open http://127.0.0.1:${GIRFAN_PORT:-8080} and type your passphrase."
echo "To stop it: docker compose down"
