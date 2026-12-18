#!/usr/bin/env bash
# Format, lint and test everything. Run before committing.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
taskpolicy -b bash scripts/test-install-guard.sh
cargo fmt --all --check
taskpolicy -b cargo clippy --workspace --all-targets -- -D warnings
taskpolicy -b cargo test --workspace
