#!/bin/sh
# Tests the contracts, the books, and both together on a chain that runs only
# on this computer. No real money and no real keys. Needs Foundry.
set -e
cd "$(dirname "$0")/.."
forge="${FOUNDRY:-$HOME/.foundry/bin}/forge"
(cd contracts && "$forge" fmt --check && "$forge" test)
cargo test -p market -p paid -- --include-ignored
