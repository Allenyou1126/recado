#!/usr/bin/env bash
# Generate or compare metadata exclusively against a disposable PG19 instance.
set -euo pipefail
mkdir -p target
out=$(mktemp -d "$PWD/target/sqlx.XXXXXXXX")
export SQLX_OFFLINE_DIR="$out"
bash scripts/test-db.sh bash -ec '
for file in migrations/*.sql; do
  docker exec -i "${RECADO_TEST_CONTAINER:?}" psql -q -X -U postgres -d recado_test -v ON_ERROR_STOP=1 < "$file"
done
SQLX_OFFLINE=false cargo check --locked -q --lib -p recado-db
'
if [[ ${1:-} == --check ]]; then
  diff -ru .sqlx "$out"
else
  mkdir -p .sqlx
  cp "$out"/query-*.json .sqlx/
fi
