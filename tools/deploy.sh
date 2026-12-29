#!/bin/bash
# Puts all contracts on a chain.
#
#   tools/deploy.sh try  main|test FILE                 rehearsal on a local copy of the chain
#   tools/deploy.sh send main|test FILE --account NAME  for real, signed by your wallet
#
# With the word `registry` as FILE only the Registry is deployed. It needs no
# token and no other values.
#
# `send` also takes --ledger. A private key is never accepted. Nothing that is
# sent can be taken back. See docs/deploy.md.
set -euo pipefail
stop() { echo "stopped: $*" >&2; exit 1; }
[ $# -ge 3 ] || stop "usage: tools/deploy.sh try|send main|test FILE [--account NAME | --ledger]"
mode=$1 net=$2 file=$3; shift 3
for a in "$@"; do case $a in *private-key*|*mnemonic*|*unlocked*) stop "keys are not accepted here; use --account or --ledger";; esac; done
here="$(cd "$(dirname "$0")/.." && pwd)"
bin="${FOUNDRY:-$HOME/.foundry/bin}"
case $net in
  main) id=4663;  rpc=https://rpc.mainnet.chain.robinhood.com ;;
  test) id=46630; rpc=https://rpc.testnet.chain.robinhood.com ;;
  *) stop "the network is main or test" ;;
esac
cast="$bin/cast"
if [ "$file" != registry ]; then
# shellcheck disable=SC1090
source "$file"
# The address is kept in one place only.
if [ $net = main ]; then
  official="$(tr -d '[:space:]' < "$here/token.address")"
  [ -n "$official" ] || stop "token.address is empty; use tools/set-token.sh first"
  : "${TOKEN_AT:=$official}"
  [ "$(tr A-F a-f <<<"$TOKEN_AT")" = "$(tr A-F a-f <<<"$official")" ] || stop "TOKEN_AT is not the address in token.address"
fi

need() { for n in "$@"; do [ -n "${!n:-}" ] || stop "$n is empty in $file"; done; }
[ -n "${TOKEN_AT:-}" ] || need TOKEN_NAME TOKEN_HOLDER
need TOKEN_SYMBOL TOKEN_SUPPLY TREASURY OWNER GUARDIAN PAYOUT_PROPOSER PAYOUT_APPROVER \
  PAYOUT_BATCH_CAP PAYOUT_DAY_CAP ARBITER ESCROW_REVIEW ESCROW_ARBITER_TIME DEPOSIT_APPEAL DEPOSIT_ARBITER_TIME \
  DEPOSIT_COOLDOWN DEPOSIT_CAPS BURN_PROPOSER BURN_APPROVER_A BURN_APPROVER_B BURN_DELAY BURN_SPEND_CAP BURN_CAP
for n in ${TOKEN_AT:+TOKEN_AT} $([ -n "${TOKEN_AT:-}" ] || echo TOKEN_HOLDER) TREASURY OWNER GUARDIAN PAYOUT_PROPOSER PAYOUT_APPROVER ARBITER BURN_PROPOSER BURN_APPROVER_A BURN_APPROVER_B; do
  [[ ${!n} =~ ^0x[0-9a-fA-F]{40}$ ]] || stop "$n is not an address"
  printf -v "$n" %s "$("$cast" to-check-sum-address "${!n}")"
done
units() { "$cast" to-wei "$1"; }
caps="[$(for c in $(tr -d '[] ' <<<"$DEPOSIT_CAPS" | tr , ' '); do units "$c"; done | awk '{print $1}' | paste -sd, -)]"
fi

[ "$("$cast" chain-id --rpc-url "$rpc")" = $id ] || stop "$rpc is not chain $id"
code() { "$cast" code --rpc-url "$rpc" "$1"; }

if [ "$mode" = send ]; then
  [ -z "$(git -C "$here" status --porcelain)" ] || stop "there are changes that are not committed"
  if [ $net = main ] && [ "$file" != registry ]; then
    # A lost or stolen key of one person must not be enough.
    for n in OWNER TREASURY $([ -n "${TOKEN_AT:-}" ] || echo TOKEN_HOLDER); do
      [ "$(code "${!n}")" != 0x ] || stop "$n must be a wallet that needs several people (a contract), and ${!n} is not one"
    done
  fi
  (cd "$here/contracts" && "$bin/forge" test >/dev/null) || stop "the tests fail"
  from="$("$cast" wallet address "$@")"
  sign=("$@" --from "$from")
  echo "Network:  $net (chain $id)"
  echo "Pays gas: $from, which has $("$cast" balance --ether --rpc-url "$rpc" "$from") ETH"
  if [ "$file" = registry ]; then
    TOKEN_SYMBOL=registry
    echo "Only the Registry. It has no owner, holds no money, and anyone can use it."
  else
    if [ -n "${TOKEN_AT:-}" ]; then echo "Token:    $TOKEN_SYMBOL at $TOKEN_AT, there already"
    else echo "Token:    $TOKEN_NAME ($TOKEN_SYMBOL), $TOKEN_SUPPLY in all, to $TOKEN_HOLDER"; fi
    echo "Owner:    $OWNER"
    echo "Treasury: $TREASURY"
  fi
  [ $net = test ] || echo "This is REAL. It cannot be changed or taken back."
  read -r -p "Type $([ "$file" = registry ] && echo "the word registry" || echo "the symbol of the token") to go on: " typed
  [ "$typed" = "$TOKEN_SYMBOL" ] || stop "nothing was sent"
elif [ "$mode" = try ]; then
  port=$((20000 + RANDOM % 20000))
  "$bin/anvil" --fork-url "$rpc" --host 127.0.0.1 --port $port --silent & copy=$!
  trap 'kill $copy 2>/dev/null' EXIT
  rpc=http://127.0.0.1:$port
  for _ in $(seq 60); do kill -0 $copy 2>/dev/null || break; "$cast" chain-id --rpc-url "$rpc" >/dev/null 2>&1 && break; sleep 0.5; done
  "$cast" chain-id --rpc-url "$rpc" >/dev/null 2>&1 || stop "the local copy did not start; the network may be busy, try again in a minute"
  # A public test key of Anvil, worth nothing, and only used on the local copy
  key=0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80
  from="$("$cast" wallet address $key)"
  "$cast" rpc --rpc-url "$rpc" anvil_setBalance "$from" 0xde0b6b3a7640000 >/dev/null
  sign=(--private-key $key)
else
  stop "the first word is try or send"
fi
before=$("$cast" balance --rpc-url "$rpc" "$from")

put() { # NAME VARIABLE ARGUMENTS...
  local name=$1 var=$2 out at; shift 2
  if [ -n "${!var:-}" ]; then
    [ "$("$cast" code --rpc-url "$rpc" "${!var}")" != 0x ] || stop "there is no contract at $var"
    echo "$var=\"${!var}\"   # was there already"; return
  fi
  local args=(); [ $# -eq 0 ] || args=(--constructor-args "$@")
  out=$(cd "$here/contracts" && "$bin/forge" create "src/$name.sol:$name" --broadcast --json --rpc-url "$rpc" \
    "${sign[@]}" ${args[@]+"${args[@]}"}) || stop "$name was not deployed. Addresses printed above, if any, are there: put them into your file"
  at=$(sed -n 's/.*"deployedTo": *"\([^"]*\)".*/\1/p' <<<"$out")
  [ -n "$at" ] || stop "$name: $out"
  printf -v "$var" %s "$at"
  echo "$var=\"$at\""
}
finish() {
  after=$("$cast" balance --rpc-url "$rpc" "$from")
  echo "$1 Gas: $("$cast" from-wei "$(echo "$before - $after" | bc)") ETH"
  [ "$mode" = send ] || echo "This was a rehearsal on a local copy. Nothing was sent to the chain."
}
if [ "$file" = registry ]; then
  put Registry REGISTRY_AT
  want=$(cd "$here/contracts" && "$bin/forge" inspect src/Registry.sol:Registry deployedBytecode)
  [ "$("$cast" code --rpc-url "$rpc" "$REGISTRY_AT")" = "$want" ] || stop "the code at $REGISTRY_AT is not ours"
  finish "The Registry is there, with exactly our code."
  exit
fi
is() { # ADDRESS QUESTION EXPECTED
  local got; got=$("$cast" call --rpc-url "$rpc" "$1" "$2" | sed 's/ \[.*//; s/^"//; s/"$//')
  [ "$got" = "$3" ] || stop "$2 at $1 says $got, not $3"
}
if [ -n "${TOKEN_AT:-}" ]; then # A wrong token could never be corrected later, so look first.
  is "$TOKEN_AT" 'symbol()(string)' "$TOKEN_SYMBOL"
  is "$TOKEN_AT" 'decimals()(uint8)' 18
  # Anyone may have burned some of theirs, so less is fine and more is not.
  now=$("$cast" call --rpc-url "$rpc" "$TOKEN_AT" 'totalSupply()(uint256)' | sed 's/ .*//')
  [ "$(echo "$now > 0 && $now <= $(units "$TOKEN_SUPPLY")" | bc)" = 1 ] || stop "the supply of $TOKEN_AT is $now"
  "$cast" code --rpc-url "$rpc" "$TOKEN_AT" | grep -q 42966c68 || stop "$TOKEN_AT cannot burn, which the Buyback needs"
  there=1
fi
put Token TOKEN_AT "$TOKEN_NAME" "$TOKEN_SYMBOL" "$(units "$TOKEN_SUPPLY")" "$TOKEN_HOLDER"
put Checkout CHECKOUT_AT "$TOKEN_AT" "$TREASURY"
put Payouts PAYOUTS_AT "$TOKEN_AT" "$TREASURY" "$OWNER" "$GUARDIAN" "$PAYOUT_PROPOSER" "$PAYOUT_APPROVER" \
  "$(units "$PAYOUT_BATCH_CAP")" "$(units "$PAYOUT_DAY_CAP")"
put Escrow ESCROW_AT "$TOKEN_AT" "$ARBITER" "$ESCROW_REVIEW" "$ESCROW_ARBITER_TIME"
put Collateral COLLATERAL_AT "$TOKEN_AT" "$ARBITER" "$DEPOSIT_APPEAL" "$DEPOSIT_ARBITER_TIME" "$DEPOSIT_COOLDOWN" "$caps"
put Registry REGISTRY_AT
put Buyback BUYBACK_AT "$TOKEN_AT" "$OWNER" "$GUARDIAN" "$BURN_PROPOSER" "$BURN_APPROVER_A" "$BURN_APPROVER_B" \
  "$BURN_DELAY" "$(units "$BURN_SPEND_CAP")" "$(units "$BURN_CAP")"

# Ask the chain, not this script, whether everything is as it was written.
[ -z "${TOKEN_NAME:-}" ] || is "$TOKEN_AT" 'name()(string)' "$TOKEN_NAME"
is "$TOKEN_AT" 'symbol()(string)' "$TOKEN_SYMBOL"
[ -n "${there:-}" ] || is "$TOKEN_AT" 'totalSupply()(uint256)' "$(units "$TOKEN_SUPPLY")"
for at in "$CHECKOUT_AT" "$PAYOUTS_AT" "$ESCROW_AT" "$COLLATERAL_AT" "$BUYBACK_AT"; do is "$at" 'token()(address)' "$TOKEN_AT"; done
for at in "$CHECKOUT_AT" "$PAYOUTS_AT"; do is "$at" 'treasury()(address)' "$TREASURY"; done
for at in "$PAYOUTS_AT" "$BUYBACK_AT"; do is "$at" 'owner()(address)' "$OWNER"; is "$at" 'guardian()(address)' "$GUARDIAN"; done
for at in "$ESCROW_AT" "$COLLATERAL_AT"; do is "$at" 'arbiter()(address)' "$ARBITER"; done
is "$BUYBACK_AT" 'enabled()(bool)' false
finish "All seven are there and answer as written."
