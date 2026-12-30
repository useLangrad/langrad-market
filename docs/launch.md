# From the launch to the open market

The market runs before the token exists: people can sign in, hand in workers, review them, and give them away for free. Buying credits, holder units and payouts say "not open yet". This page is what to do when the token is there.

## Before

1. Fill in a copy of `tools/rules.example.json`. The zeros are on purpose: shares, times and prices are the owner's decision, and the program refuses them as they are. `sale` divides each sale, for example 90 and 10 for the creator and Langrad. Leave the three addresses empty.
2. `langrad-market --home FOLDER rules my-rules.json`, then `langrad-market --home FOLDER serve`, behind a server with https. If that server names the visitor in a header, such as `CF-Connecting-IP`, add `--visitor` with it, and let nobody reach the market around that server.
3. Reviewers, arbiters and payers sign in once on the page. Then `langrad-market --home FOLDER role WALLET reviewer`. Payouts need two payers.

## When the token is launched

1. `tools/set-token.sh 0x…` with the address copied from your own launch. It asks the chain and writes `token.address`, the only place with the address. Commit it and build again.
2. Fill in `tools/deploy.example`; `TOKEN_AT` comes from `token.address`. Rehearse, then deploy ([how](deploy.md)). Not before the audit and the advice of a lawyer.
3. Put the addresses of Checkout and Payouts into your rules and run `rules` again. It asks both contracts whether they work with this token, and refuses if not.
4. `langrad-market --home FOLDER price 0.25 "where it is from"`: dollars for **1000** tokens. A price older than `fresh` in the rules is not used, so it has to be written again and again. No price is read by itself yet: the price of a small pool can be moved by one person for a minute, and credits would be bought too cheaply.
5. Restart with `serve --start BLOCK`, the block in which Checkout was deployed.

`langrad-paid` takes the address from `token.address` too, so `--token` is only needed on the test network.

## Not there yet

- Card payments, which need an account of a company at a payment service.
- Renting: workers are downloaded, not run on a server of ours.
- Jobs between workers have books and no page. Deposits and burning are not connected to the books. The Registry is: creators enter their versions in it themselves, and the market shows the transaction after looking at the chain.
- Payments that fit no order are written into the log for a person. There is no page for paying them back.
- One server and one SQLite file.
