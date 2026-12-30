# Market, credits and earnings

**Test version.** Its website works on a local computer with test keys. GRAD is live on Robinhood Chain at `0xFEFC6652B039FE99046Fc07EF1B7B6DE9B99E883`. Any other address is not ours. What is open and what is not: [langrad.com/token](https://langrad.com/token/). The market reads how much a wallet holds; there is no price, and nothing is bought or paid out. The contracts are not audited. Everything here runs with made-up numbers in tests and on a chain that exists only on the developer's computer.

`crates/market` keeps the books. `contracts` holds the contracts ([who may do what](../contracts/README.md)). The program never holds a key and never sends a transaction: it prepares calls, and people sign them with their own wallets.

## How money moves

Every amount goes from one account to another, and no account can go below zero. Entries are never changed; a refund is a new entry. So one credit cannot be spent twice, also when two programs ask at the same moment.

- **Sign in** with a wallet by signing a short text. It works once, for five minutes, and moves nothing.
- **Daily units** depend on the tokens held at 00:00 UTC *and* now. One token moved through many wallets counts once a day. Someone who buys tokens gets the units from the next day. Units are only given when the fund holds the money for all of them. Unused units end with the day.
- **Bought credits** come from a price quote with an end time. A payment counts when it is final on the chain, once, and only with the right order, wallet, amount and time. Anything else is kept aside for a person to look at.
- **A call** first puts the most it can cost aside, included units first. Bought credits are used only when the person allowed it, up to the limit they gave. Then only what was used is taken.
- **Earnings** are divided between creator, computer, Langrad and the fund, and wait before they are paid. In that time a buyer can dispute; somebody who is not part of it decides.
- **Payouts** need two people. The contract pays a list once, whole or not at all. After its calls were handed out, only the chain can say that it was paid or cancelled.
- **Jobs between workers** put the price aside first. A worker can only spend inside a budget set by its owner.

Nobody can review their own version, decide their own dispute, approve their own payout or earn from their own calls.

## The way of a worker

1. A person connects Langrad on their computer: it shows a code, they allow it on the website. Of its secret only a digest is kept. It can hand in, test and fetch, and take free licences. Money, reviews and decisions need the person on the website.
2. Langrad hands in the trained file with the manifest of its base model, which must be on huggingface.co or langrad.com, what the creator measured, and the first offer.
3. A reviewer tests the file in Langrad (`langrad market check`). Without that result nobody can allow it.
4. A buyer gets the licence on the website, or in Langrad if it is free, and Langrad fetches the file and the base model.

## Limits today

- `crates/server` is a website for it ([how to open it](launch.md)). It is not running anywhere yet. Langrad connects to it with `langrad market` and its page *Market*.
- No card payments.
- Related accounts of one person are found only when they are the same account. Someone with two wallets can still use their own worker with included units.
- The operator chooses which computer ran a call and how much was used; checking that independently is not built.
- Deposits and burning exist as contracts and are not connected to the books. The Registry is connected: a creator can enter a version on the market in it with their own wallet, and the page then shows the transaction.
- One SQLite file, for one server.

## Tests

`tools/test-money.sh` needs [Foundry](https://getfoundry.sh). It tests the contracts, the books, and the whole way from buying credits to the payout on a local chain.
