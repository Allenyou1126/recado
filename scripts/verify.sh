#!/usr/bin/env bash
# Run from the workspace root. No service uses a caller-provided database.
set -euo pipefail
unset DATABASE_URL SQLX_OFFLINE_DIR
export SQLX_OFFLINE=true
if [[ -z ${PLAYWRIGHT_BROWSERS_PATH:-} && -d .local/browsers ]]; then
  export PLAYWRIGHT_BROWSERS_PATH="$PWD/.local/browsers"
fi
mkdir -p target .local/screens
printf 'Recado | %s | %s | %s\n' "$(git rev-parse --short HEAD)" "$(date -u +%FT%TZ)" "$(uname -sm)"
rustc --version
node --version
pnpm --version
cargo fmt --all --check
bash scripts/prepare-sql.sh --check
pnpm exec oxlint --deny-warnings apps/admin/app packages/sdk/src/index.ts packages/sdk/test tools tests scripts/contracts.mjs
pnpm contracts
git diff --exit-code -- openapi packages/api-client/src/generated.ts packages/sdk/src/generated.ts
pnpm -r build
pnpm -r test
cargo clippy --locked --workspace --all-targets --all-features --quiet -- -D warnings
bash scripts/test-db.sh cargo test --locked --workspace --all-features
cargo build --release --locked
target/release/recado --version
stat -c '%n: %s bytes' target/release/recado
sha256sum target/release/recado
export RECADO_TEST_BIN="$PWD/target/release/recado"
# Each fixture uses an ephemeral issuer, ports and freshly generated credentials.
bash scripts/test-db.sh node --test --test-concurrency=1 tests/*.test.mjs packages/sdk/test/server.mjs tests/browser.mjs
