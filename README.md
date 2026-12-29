# Langrad market

Credits, the marketplace, earnings and the contracts for [Langrad](https://github.com/useLangrad/langrad). Private.

**Test version.** There is no Langrad token and no real money. The contracts are not audited. Only the Registry, which holds no money, is on the main network. Do not use them with real funds.

| Folder | What is in it |
|---|---|
| `contracts` | Token, checkout, payouts, escrow, deposits, registry and burning, in Solidity ([who may do what](contracts/README.md)) |
| `crates/market` | The books: sign-in, daily units, credits, workers for sale, earnings, payouts |
| `crates/paid` | Sharing a worker whose answers cost tokens ([guide](docs/paid-answers.md)) |
| `crates/server` | The website of the market, and the operator's commands |
| `token.address` | The address of the token, empty until the launch ([then what?](docs/launch.md)) |
| `docs` | [How money moves, and the limits today](docs/market.md), [putting it on a chain](docs/deploy.md) |

## Tests

You need Rust, [Foundry](https://getfoundry.sh), and access to the main repository, from which the code that reads the chain is taken at one exact state (see `Cargo.toml`).

```sh
tools/test-money.sh
```

It tests the contracts, the books, and the whole way from buying credits to the payout on a chain that runs only on your computer. The keys in the tests are the public test keys of Anvil. Never put a real key into this repository.
