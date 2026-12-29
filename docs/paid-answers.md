# Taking GRAD for answers

`crates/paid` is a program for somebody who shares a worker through a link and wants tokens for its answers. Visitors need only a browser and a wallet.

**Not used with real money yet.** GRAD was not launched when this was written, so it has no address. It was tested with our own test token on a chain that runs only on one computer.

```sh
cargo run --release -p paid -- developer \
    --token 0x…   --wallet 0x…   --price 50   --answers 10   --public
```

- `--token` is the address of the GRAD contract. There is no default, on purpose: copycat tokens are likely, and a wrong address means answers for worthless coins. Take it from the launch itself. The program shows what the contract calls itself and asks before it starts.
- `--wallet` is your own wallet. Payments go straight there. The program never asks for its key.
- `--price` is for one pack of `--answers` answers, with two places after the point at most.

## What a visitor sees

1. The page shows the price beside the name of the worker.
2. The first question is answered with an exact amount, such as `50.004217309512 GRAD`, and the wallet. The last digits belong to this visitor alone.
3. After the payment the visitor asks again, in the same browser, and has 10 answers.

The program looks for transfers every four seconds and counts one after 50 more blocks, about six seconds (`--blocks`). That is quick but not final: if the chain took back a payment after that, the answers would be given for free. Wait longer for high prices.

## Rules of the books

- Each transfer counts once, also after a restart. The same amount can be sent again for the next pack.
- Only the right token contract, wallet and exact amount count. The owner sees every transfer that arrives and has to settle wrong amounts with the sender.
- The last digits follow from the visitor's key and a secret in the books. Nothing is saved for people who only ask for the price, so strangers cannot fill the books and keep buyers out.
- A payment that comes late, or after the price changed, gives what was agreed for its price. A token needs at least 12 places after the point.
- An answer that failed is given back. Tokens are not: the program cannot send anything.
- The books are in `~/.langrad/paid-4663.db`.

## Limits

- The visitor has to trust the person who shares the worker. Nothing forces them to answer after a payment, and Langrad takes no part and no fee.
- Answers belong to the key in the visitor's browser. Whoever clears the browser's data loses them.
- Payments sent before the program looked for the first time do not count. Deleting the books loses open payments.
- These payments are not connected to `crates/market`: its credits, its earnings and its contracts know nothing about them, so nothing is counted twice.
- Ask a lawyer before you take money: rules and taxes for tokens differ from country to country.
