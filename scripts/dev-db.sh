#!/usr/bin/env bash
# Local PostgreSQL for development and tests (docker, port 55440). Prints nothing secret.
set -euo pipefail
name=xtrackr-dev-pg
if ! docker ps --format '{{.Names}}' | grep -qx "$name"; then
  docker rm -f "$name" >/dev/null 2>&1 || true
  docker run -d --name "$name" -e POSTGRES_USER=xtrackr -e POSTGRES_PASSWORD=xtrackr -e POSTGRES_DB=xtrackr \
    -p 172.17.0.1:55440:5432 --tmpfs /var/lib/postgresql:rw postgres:18 -c fsync=off -c synchronous_commit=off >/dev/null
  for _ in $(seq 50); do docker exec "$name" pg_isready -U xtrackr >/dev/null 2>&1 && break; sleep 0.2; done
fi
echo "DATABASE_URL=postgres://xtrackr:xtrackr@172.17.0.1:55440/xtrackr"
