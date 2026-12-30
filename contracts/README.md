# Langrad contracts

Eight small Solidity contracts for an EVM chain.

**Not audited. Test networks only.** Do not put real money in them.

There are no proxies and no upgrades. A deployed contract cannot be changed.
To fix a mistake you deploy a new one.

## What each contract does

**Token.** A plain token with 18 decimals. The name, symbol, supply and first holder are given
when it is deployed. Nobody can create more, pause it or block an account. Holders can burn their
own tokens.

**Checkout.** A payer sends an exact amount straight to the treasury for an order. Each payer can
pay each order once. The payment is refused after its expiry time. The contract never holds the money.

**Payouts.** Pays a list of people from its own balance. One person proposes the hash of the exact
list, another person approves the same hash, and then anyone can send the list in to be paid. A list
is paid whole or not at all, and only once. There is a limit per list and a limit per UTC day.

**Escrow.** Holds a buyer's money for one job.

1. The buyer opens a job with a seller, amount, deadline and hash of the request.
2. The seller marks it delivered before the deadline, with a hash of the result.
3. The buyer releases the money, or opens a dispute during the review time.
4. If the buyer does nothing, the seller can claim the money after the review time.
5. If nothing was delivered by the deadline, the buyer gets the money back.
6. In a dispute the arbiter splits the money between the buyer and the seller.
7. If the arbiter does nothing in time, each side gets half. An odd unit goes to the buyer.

The seller can refund and the buyer can release at any point before the job ends. When a job ends,
the money is noted as owed. `withdraw(account)` then sends it to that account. Anyone may call it, but
the money only goes to the account it belongs to.

**Orders.** Holds what a person paid for a model made to order, in ETH or in the token.

1. The payer pays an order, named by a hash that the shop gave. The money stays in the contract.
2. The builder, the key of the server that makes the models, marks the order delivered with a hash of the
   result. The money is then the treasury's.
3. The builder can pay an order back at any time. If nothing was delivered after the wait, anyone can
   send the money back to the payer.

The money of an order can only ever go to the treasury or back to its payer. When an order ends, the
money is noted as owed, and `withdraw(account)` or `withdrawTokens(account)` sends it to that account.
A pause stops new payments only.

**Collateral.** Deposits that stand behind work.

1. A depositor puts money in for a role: provider, seller or evaluator.
2. For each job the depositor locks part of the free money and names the client.
3. The client releases it, or makes a claim with a hash of the evidence. Only that job's part is frozen.
4. The depositor can answer the claim during the appeal time.
5. The arbiter decides after the answer, or after the appeal time. The client can get at most the
   part locked for that job.
6. If the arbiter does nothing in time, everything goes back to the depositor.

Taking money out needs a request and then a waiting time.

**Registry.** Gives an agent a number that never changes. It stores who made it (never changes), who
owns it, hashes of its versions and hashes of benchmark results. A version can be revoked. A new owner
has to accept a transfer. It handles no money.

**Buyback.** Burns tokens it already holds. It is switched off when deployed. A proposal needs a new
period number, a positive surplus, a spending limit not above that surplus, the number of tokens to
burn and a hash of the evidence. Two different people must approve it, and then there is a delay. After
that anyone can carry it out within 30 days. It checks that the total supply really fell by that
number. It does not buy anything. Buying is done and recorded somewhere else.

`Base.sol` holds the shared parts: safe token transfers, the reentrancy lock, two-step ownership and pause.

## Who may do what

| Contract | Who | May do |
|---|---|---|
| Token | any holder | transfer, approve, burn own tokens |
| Checkout | anyone | pay an order |
| Payouts | proposer | propose a list, cancel |
| Payouts | approver (never the proposer) | approve a list, cancel |
| Payouts | anyone | carry out an approved list |
| Payouts | guardian | pause, nothing else |
| Payouts | owner | set roles, limits and guardian, pause, unpause, cancel, withdraw to the treasury only, offer ownership |
| Escrow | buyer | open, release, dispute |
| Escrow | seller | deliver, refund |
| Escrow | arbiter | split a disputed job between its buyer and seller |
| Escrow | anyone | late refund, claim for the seller after the review time, settle when the arbiter is silent, trigger a withdrawal |
| Orders | anyone | pay an order, trigger a withdrawal, send an undelivered order's money back after the wait |
| Orders | builder | mark an order delivered, pay one back at any time |
| Orders | guardian | pause new payments, nothing else |
| Orders | owner | name another builder, pause, unpause, offer ownership |
| Collateral | depositor | deposit, lock for a job, answer a claim, request, cancel and make a withdrawal |
| Collateral | client of the job | release, claim |
| Collateral | arbiter | decide a claim, up to that job's part |
| Collateral | anyone | release after the claim time, settle when the arbiter is silent, trigger payment of an award |
| Registry | anyone | register an agent |
| Registry | owner of the agent | add and revoke versions, add benchmark hashes, offer a transfer |
| Registry | named new owner | accept the transfer |
| Buyback | proposer | propose, cancel |
| Buyback | approver A and approver B | approve, cancel |
| Buyback | guardian | pause, nothing else |
| Buyback | owner | switch on and off, set roles, limits and guardian, pause, unpause, cancel, offer ownership |
| Buyback | anyone | carry out an approved proposal after the delay |

The owner of Payouts and Buyback is meant to be a multisig. The arbiter should be people, not a program,
and also a multisig. The contracts cannot check either of these.

## Known limits

- The Payouts owner can change both the roles and the limits, so a stolen owner key can still pay money
  out to anyone. The owner must be a well protected multisig.
- Changing the proposer or approver makes all open batches and proposals useless. Propose them again under
  a new id. Changing the guardian does not do this.
- An approved batch has no end date. Cancel it if it should not be paid any more.
- The payout day limit starts again at midnight UTC, so up to two days' limit can go out around midnight.
- A payout list needs payees in rising address order, without repeats, and at most 200 of them. If the
  token refuses one payee, the whole list fails. Cancel it and propose a list without that payee.
- Checkout lets the payer choose the amount and expiry. Whoever gives the credit must check that the token,
  treasury, order, payer, amount and expiry in the event match the quote, and wait until the block is final.
- The arbiter address and all waiting times in Escrow and Collateral are fixed at deployment. A lost or
  bad arbiter can only be replaced by deploying a new contract.
- A buyer who does nothing during the review time pays the seller, even for a bad result.
- The half and half rule can reward a dishonest side when the arbiter is silent.
- Escrow and Collateral have no pause and no admin.
- The Orders builder is one key on a server. Whoever has it can mark every open order delivered without
  building anything, which gives the money to the treasury, or pay every order back. It cannot send money
  anywhere else. The owner can name another builder.
- Orders lets the payer choose the amount. Whoever builds must check that the order, payer, currency,
  amount and expiry in the event match the quote, wait until the block is final, and pay back what does
  not match.
- An order paid to Orders by a contract that refuses ETH can be paid back only once that contract takes ETH.
- The treasury and the wait of Orders are fixed at deployment, and so is whether it takes a token.
- In Collateral the arbiter decides once. There is no second appeal after that decision.
- A cooldown only delays money that is not locked. It is not at risk while it waits.
- A Buyback period is used up by its first proposal, even if that is cancelled or runs out. The spending
  limit and surplus are only reported numbers. The contract cannot check the purchase.
- Tokens sent to Buyback can only be burned, never taken out. If the buyback stays off, they stay there.
- Tokens sent straight to Checkout, Escrow, Collateral or Orders with a plain transfer are lost. Orders
  refuses ETH that comes without an order.
- Tokens that take a fee on transfer are refused. Tokens that change balances by themselves must not be used.
- Hashes are stored as given. The Registry cannot tell what a hash stands for, whether a benchmark is real,
  or whether somebody copied another agent's hash. Hash short or guessable data together with a random value.
- Addresses and all events are public for ever.
- Times use the block time, which the chain operator can shift a little. Do not use windows of only a few minutes.

## Running the tests

You need Foundry and the 0.8.30 Solidity compiler. Nothing is downloaded.

```sh
cd contracts
forge fmt --check
forge build
forge test
```

Fuzz tests run 1000 times each. The invariant tests make long random series of calls and check the balances
after every one.
