# Putting the contracts on a chain

**The Registry and Orders are on the main network.** The Registry since 29 December 2026, at `0x8d024a3762E057c63Fc848E55dD188cd7a3C74D7`; it holds no money. Orders since 30 December 2026, at `0xebc34523cEeD46d6089D4a206C66067fFD3d7823`; it holds what customers of langrad.com/own-model pay, in ETH or GRAD, until their model is delivered or the money goes back. Neither is audited. Nothing else is deployed. What is sent to the main network cannot be changed or taken back.

## Before the main network

1. Decide every value in `tools/deploy.example`. The name, the symbol, the number of tokens, the arbiter, the time limits and the treasury of the checkout can never be changed later.
2. Make wallets that need several people for `OWNER`, `TREASURY` and `TOKEN_HOLDER`. The script refuses the wallet of a single person there.
3. Have the contracts audited by people outside the team, and correct what they find.
4. Ask a lawyer about selling the token, daily units for holders, and burning.
5. Deploy to the test network and use everything there for some weeks.

## The token comes from Pons

Decided on 29 December 2026: symbol GRAD, 1,000,000,000 tokens, launched through Pons. Its address goes into `TOKEN_AT`; our own `Token` contract is then not deployed.

Tried on a local copy of the main network with tokens that others launched through the current Pons factory (`0x7eD598BcEf8bd9Edd8C97A195C6d13f40801EC7e`): payment through `Checkout` and `burn` work, the script accepts such a token, and there are 18 decimals and no way to make more. Tokens of the first Pons version have no `burn`; the script refuses them.

What this means:

- All tokens start on the sale curve of Pons. Nobody at Langrad holds any at the start. Tokens for the treasury, the holder fund or creators have to be bought.
- Name, symbol and all rules of the token are fixed at the launch.
- Deploy the other contracts only after the launch, when the address is known.

## Commands

```sh
cp tools/deploy.example my.deploy          # outside this repository; only public addresses
tools/deploy.sh try main my.deploy         # rehearsal on a local copy; sends nothing
cast wallet import deployer --interactive  # your own key, encrypted on your computer
tools/deploy.sh send test my.deploy --account deployer
tools/deploy.sh send main my.deploy --account deployer
```

Use a new wallet for `deployer` that holds only a little ETH for gas. It has no rights over the contracts afterwards. `send` runs all tests, shows the plan and asks for the symbol of the token. Then it asks each contract whether it has the values you wrote. If it stops halfway, put the printed addresses into your file and run it again.

In the rehearsal on 29 December 2026 all seven cost about 0.0001 ETH. The real cost can be higher, because the copy does not know all fees of the chain.

## Only the Registry

The Registry needs no token, has no owner and holds no money, so it can go first. The other six get the address of the token when they are made and can never change it.

```sh
tools/deploy.sh try main registry
tools/deploy.sh send main registry --account deployer
```

`tools/go-live.sh` does all of it in one go for the owner of the wallet: it makes a new encrypted wallet, waits for the ETH, and deploys.

## Known doubts for the audit

- Whoever controls `OWNER` can change who pays out, at once. A waiting time would help.
- If the arbiter never answers, a job is divided in half and a deposit goes back in full.
- Jobs and deposits cannot be paused.
- The daily limit of payouts follows days in UTC, so two limits can be used around midnight.
