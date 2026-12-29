#!/bin/bash
# Writes the address of the launched token into token.address, the one place
# where it is kept, after asking the chain about it. Sends nothing.
#
#   tools/set-token.sh 0x…          the address, copied from your own launch
#
# Another person can copy the name, the symbol and the supply. So this cannot
# tell whether the address is really yours: compare it with your launch.
set -euo pipefail
stop() { echo "stopped: $*" >&2; exit 1; }
here="$(cd "$(dirname "$0")/.." && pwd)"
cast="${FOUNDRY:-$HOME/.foundry/bin}/cast"
rpc="${RPC:-https://rpc.mainnet.chain.robinhood.com}" # RPC is for the test
file="${TOKEN_FILE:-$here/token.address}"
at="${1:-}"
[[ $at =~ ^0x[0-9a-fA-F]{40}$ ]] || stop "give the address of the token: 0x and 40 digits"
# A wrong letter changes the capitals of an address, so mixed ones are checked.
right="$("$cast" to-check-sum-address "$at")"
low="$(tr A-F a-f <<<"$at")"
[ "$at" = "$low" ] || [ "$at" = "$right" ] || stop "a letter is wrong: the capitals do not fit this address"
old="$(tr -d '[:space:]' < "$file" 2>/dev/null || true)"
[ -z "$old" ] || [ "$old" = "$right" ] || stop "token.address already names $old. Change it by hand only if you are sure"
[ "$("$cast" chain-id --rpc-url "$rpc")" = 4663 ] || stop "this is not Robinhood Chain"
code="$("$cast" code --rpc-url "$rpc" "$at")"
[ "$code" != 0x ] || stop "there is no contract at $at"
ask() { "$cast" call --rpc-url "$rpc" "$at" "$1" | sed 's/ \[.*//; s/^"//; s/"$//'; }
symbol="$(ask 'symbol()(string)')" places="$(ask 'decimals()(uint8)')" all="$(ask 'totalSupply()(uint256)')"
[ "$symbol" = GRAD ] || stop "it calls itself $symbol, not GRAD"
[ "$places" = 18 ] || stop "it has $places places after the point, not 18"
most="$("$cast" to-wei 1000000000)"
[ "$(echo "$all > 0 && $all <= $most" | bc)" = 1 ] || stop "its supply is $all"
grep -q 42966c68 <<<"$code" || stop "it cannot burn, which the Buyback needs"
echo "$right" > "$file"
echo "$right is in token.address now."
echo "It calls itself GRAD, with 18 places and at most 1,000,000,000 tokens."
echo "Compare the address once more with your own launch. Next: docs/launch.md"
