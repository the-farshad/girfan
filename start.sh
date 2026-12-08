#!/bin/sh
# Builds and starts girfan in Docker, running as you, and keeps it running.
set -e
cd "$(dirname "$0")"
export GIRFAN_UID="${GIRFAN_UID:-$(id -u)}" GIRFAN_GID="${GIRFAN_GID:-$(id -g)}"
# settings from .env, such as GIRFAN_CONFIG_GIT
[ -f .env ] && { set -a; . ./.env; set +a; }
mkdir -p "${GIRFAN_DATA:-data}" "${GIRFAN_CONFIG:-config}"
if [ -n "$GIRFAN_CONFIG_GIT" ]; then
    if [ -d "${GIRFAN_CONFIG:-config}/.git" ]; then
        git -C "${GIRFAN_CONFIG:-config}" pull -q --ff-only
    else
        git clone -q "$GIRFAN_CONFIG_GIT" "${GIRFAN_CONFIG:-config}"
    fi
fi
docker compose up -d --build
echo "girfan is running: open http://127.0.0.1:${GIRFAN_PORT:-8080} and type your passphrase."
echo "To stop it: docker compose down"
