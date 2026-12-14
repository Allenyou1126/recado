#!/usr/bin/env bash
# Never use the caller's database. Publish only on a random loopback port.
set -euo pipefail
password="$(openssl rand -hex 20)"
container=$(docker run --rm -d -p 127.0.0.1::5432 -e POSTGRES_PASSWORD="$password" -e POSTGRES_DB=recado_test postgres:19)
trap 'docker stop -t 2 "$container" >/dev/null' EXIT
port=$(docker port "$container" 5432/tcp)
export DATABASE_URL="postgres://postgres:${password}@${port}/recado_test"
export RECADO_TEST_CONTAINER="$container"
export SQLX_OFFLINE=true
for _ in {1..90}; do
  if docker exec "$container" pg_isready -h 127.0.0.1 -d recado_test -U postgres >/dev/null 2>&1; then
    docker exec "$container" psql -U postgres -d recado_test -Atc 'SHOW server_version;'
    "$@"
    exit 0
  fi
  sleep .25
done
echo 'Isolated PostgreSQL did not become ready' >&2
exit 1
