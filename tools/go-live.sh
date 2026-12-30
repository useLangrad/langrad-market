#!/bin/bash
# Everything for putting the Registry on the main network, for the person who
# owns the wallet: makes a new wallet, waits for a little ETH, then deploys.
# The key is encrypted with your password and stays on this computer.
#
#   tools/go-live.sh              the Registry
#   tools/go-live.sh my.orders    only Orders, from a file made from tools/orders.example
set -euo pipefail
what=${1:-registry}
[ "$what" = registry ] || [ -f "$what" ] || { echo "stopped: there is no file $what" >&2; exit 1; }
here="$(cd "$(dirname "$0")" && pwd)"
export FOUNDRY="${FOUNDRY:-$HOME/.foundry/bin}"
cast="$FOUNDRY/cast"
rpc=https://rpc.mainnet.chain.robinhood.com
keys="$HOME/.foundry/keystores" name=langrad-deployer
note="$HOME/.foundry/$name.address"

if [ ! -e "$keys/$name" ]; then
  mkdir -p "$keys"; chmod 700 "$keys"
  echo "1. A new wallet. Choose a password and do not forget it: nobody can restore it."
  made=$("$cast" wallet new "$keys" "$name")
  grep -oE '0x[0-9a-fA-F]{40}' <<<"$made" | head -1 > "$note"
  chmod 600 "$keys/$name"
fi
[ -s "$note" ] || "$cast" wallet address --account "$name" > "$note"
at=$(cat "$note")
[[ $at =~ ^0x[0-9a-fA-F]{40}$ ]] || { echo "stopped: the address of the wallet is not known; delete $note and try again" >&2; exit 1; }

echo
echo "2. Send 0.001 ETH to this address, on ROBINHOOD CHAIN (number 4663) and no other network:"
echo
echo "   $at"
echo
echo "   Waiting for it. Ctrl-C ends this; the same command continues later."
while :; do
  has=$("$cast" balance --rpc-url "$rpc" "$at" 2>/dev/null || echo 0)
  [ "$(echo "$has >= 200000000000000" | bc)" = 1 ] && break
  sleep 10
done
echo "   It arrived."
echo
echo "3. $([ "$what" = registry ] && echo "The Registry" || echo "Orders, as written in $what"). Your password is asked for twice."
exec "$here/deploy.sh" send main "$what" --account "$name"
