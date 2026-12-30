#!/bin/bash
# Puts the contract Vault on a chain. It burns the token of token.address.
#
#   tools/vault.sh try  main|test                 rehearsal on a local copy of the chain
#   tools/vault.sh send main|test --account NAME  for real, signed by your wallet
#
# `send` also takes --ledger. A private key is never accepted. Nothing that is
# sent can be taken back.
set -euo pipefail
stop() { echo "stopped: $*" >&2; exit 1; }
[ $# -ge 2 ] || stop "usage: tools/vault.sh try|send main|test [--account NAME | --ledger]"
mode=$1 net=$2; shift 2
for a in "$@"; do case $a in *private-key*|*mnemonic*|*unlocked*) stop "keys are not accepted here; use --account or --ledger";; esac; done
here="$(cd "$(dirname "$0")/.." && pwd)"
bin="${FOUNDRY:-$HOME/.foundry/bin}"
case $net in
  main) id=4663;  rpc=https://rpc.mainnet.chain.robinhood.com ;;
  test) id=46630; rpc=https://rpc.testnet.chain.robinhood.com ;;
  *) stop "the network is main or test" ;;
esac
token="$(tr -d '[:space:]' < "$here/token.address")"
[[ $token =~ ^0x[0-9a-fA-F]{40}$ ]] || stop "token.address holds no address"
[ "$("$bin/cast" chain-id --rpc-url "$rpc")" = "$id" ] || stop "the chain service answers for another chain"
[ "$("$bin/cast" code --rpc-url "$rpc" "$token")" != 0x ] || stop "there is no token at $token on this chain"
echo "token $token ($("$bin/cast" call --rpc-url "$rpc" "$token" 'symbol()(string)')) on chain $id"

check() { # address, chain service
  [ "$("$bin/cast" call --rpc-url "$2" "$1" 'token()(address)' | tr A-F a-f)" = "$(echo "$token" | tr A-F a-f)" ] || stop "the contract at $1 names another token"
  [ "$("$bin/cast" call --rpc-url "$2" "$1" 'total()(uint256)')" = 0 ] || stop "the contract at $1 does not start at zero"
  echo "Vault is there and answers as written: $1"
}
cd "$here/contracts"
case $mode in
  try)
    port=8597
    "$bin/anvil" --fork-url "$rpc" --port $port --silent & node=$!
    trap 'kill $node 2>/dev/null' EXIT
    for _ in $(seq 1 50); do "$bin/cast" chain-id --rpc-url http://127.0.0.1:$port >/dev/null 2>&1 && break; sleep 0.2; done
    # The first key that anvil always makes; it holds test money on the local copy only.
    out="$("$bin/forge" create src/Vault.sol:Vault --rpc-url http://127.0.0.1:$port --broadcast --unlocked --from 0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266 --constructor-args "$token")"
    at="$(echo "$out" | sed -n 's/^Deployed to: //p')"
    [ -n "$at" ] || stop "the rehearsal did not deploy: $out"
    check "$at" http://127.0.0.1:$port
    echo "rehearsal only: nothing was sent to the real chain" ;;
  send)
    [ $# -ge 1 ] || stop "send needs --account NAME or --ledger"
    out="$("$bin/forge" create src/Vault.sol:Vault --rpc-url "$rpc" --broadcast "$@" --constructor-args "$token")"
    echo "$out"
    at="$(echo "$out" | sed -n 's/^Deployed to: //p')"
    [ -n "$at" ] || stop "nothing was deployed"
    check "$at" "$rpc" ;;
  *) stop "the first word is try or send" ;;
esac
