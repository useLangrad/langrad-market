# Langrad market

The marketplace of [Langrad](https://langrad.com): people offer AI workers they taught, a reviewer tests each one, and others get them. It is live at **[market.langrad.com](https://market.langrad.com)**.

![The market: workers that were tested and looked at by a reviewer](docs/images/market.png)

> **Test version.** Every worker is free. GRAD is live on Robinhood Chain at `0xFEFC6652B039FE99046Fc07EF1B7B6DE9B99E883`. Any other address is not ours. What is open and what is not: [langrad.com/token](https://langrad.com/token/). The contracts are not audited. The Registry and Orders are on the main network. Orders takes real payments without an audit. Do not use the other contracts with real funds.

[Website](https://market.langrad.com) · [Langrad](https://langrad.com) · [Docs](https://langrad.com/docs/#market) · [X](https://x.com/useLangrad) · [GitHub](https://github.com/useLangrad)

## What you see there

### Workers, with what the tests said

Everybody can look around without a wallet. Each card shows the model the worker was trained on, and how many of 100 general questions it answered right before and after it was taught. That shows whether teaching damaged it, not how good it is at its own task.

![The list of workers, each with its results before and after teaching and its entry on the chain](docs/images/workers.png)

### One worker

The creator's result and the reviewer's result are shown side by side. To get a worker you connect a wallet; signing in is one signed text and moves nothing.

![One worker: its price, and what its creator and a reviewer measured](docs/images/worker.png)

### List your own

Four steps from Langrad on your computer: teach, connect once, test and hand in, review. Or upload the file of a worker on the page itself, for a model that is on the market already.

![Four steps to list a worker of your own](docs/images/list-yours.png)

![The form to upload a worker's file on the page](docs/images/upload.png)

## How it works

| Part | What it does |
|---|---|
| Sign-in | A wallet signs a short text. The window shows only wallets installed in the browser. Nothing is locked, sent or approved |
| Handing in | From Langrad (`langrad market publish`), which first asks 100 general questions with and without what the worker learned and shows every correction it learned from. Or on the page, with a file and a model that is listed already |
| What is listed | The small file with what a worker learned, up to 256 MB. The model under it must be on Hugging Face, so that everybody can get the same one |
| Review | A reviewer fetches the file, measures the same questions on their own computer, and only then can allow it. Nobody reviews their own work |
| On the chain | The creator can enter a listed version in the public Registry on Robinhood Chain: which wallet made it and the SHA-256 of its file. The market asks the chain before it shows the transaction |
| Money | Credits, buying, earnings and payouts are built and tested here, and closed on the live market until the audit |

The Registry is at `0x8d024a3762E057c63Fc848E55dD188cd7a3C74D7` on Robinhood Chain (chain 4663). It holds no money and is not audited.

## Where it runs

- The website and its books are one Rust program (`crates/server`) in a container on Cloudflare, behind a Worker (`cloudflare`).
- The books are kept in Postgres at Neon after every change, so a restart loses nothing. The files of workers are kept in a Durable Object.
- No chat of any user is stored here. Langrad itself runs on the user's computer.

```sh
cd cloudflare && ./build.sh && npx cf deploy
```

## Folders

| Folder | What is in it |
|---|---|
| `contracts` | Token, checkout, payouts, escrow, deposits, registry and burning, in Solidity ([who may do what](contracts/README.md)) |
| `crates/market` | The books: sign-in, daily units, credits, workers on offer, reviews, earnings, payouts |
| `crates/paid` | Sharing a worker whose answers cost tokens ([guide](docs/paid-answers.md)) |
| `crates/server` | The website of the market, and the operator's commands |
| `wallet` | The window in which a visitor chooses a wallet |
| `cloudflare` | The Worker, the container and the rules of the live market |
| `token.address` | The address of the token, the one place where it is kept ([then what?](docs/launch.md)) |
| `docs` | [How money moves, and the limits today](docs/market.md), [putting it on a chain](docs/deploy.md) |

## Tests

You need Rust, [Foundry](https://getfoundry.sh), and access to the main repository, from which the code that reads the chain is taken at one exact state (see `Cargo.toml`).

```sh
cargo test --workspace
tools/test-money.sh
```

The second one tests the contracts, the books, and the whole way from buying credits to the payout on a chain that runs only on your computer. The keys in the tests are the public test keys of Anvil. Never put a real key into this repository.

## What is not there yet

- Paid workers and payouts.
- An audit of the contracts by people outside the team.
- More than one reviewer: today one wallet reviews everything.
- A check for secrets in a file that is uploaded on the page. Langrad itself checks before it hands in; on the page the reviewer is the only check.
