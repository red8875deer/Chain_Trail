# Truth sources of the measured error rates

The corpus behind `docs/TRACING.md`'s "Measured error rates" section (ADR-0015 point 2,
ADR-0035 Part B). Each file here is gzip-compressed JSON written by
`cargo run -p ct-verify --example error_rates -- <wasabi|court|bitfinex>` (`wasabi-sources`
re-checks the pinned Wasabi files without reading the chain again) and read by
`cargo test -p ct-verify --test error_rates`, which recomputes every row from it. The format
is `corpus.rs`. Every source file is pinned by its SHA-256 in the builder, so a changed
document stops the run until it has been read again.

| File | Row(s) | Truth source |
|---|---|---|
| `wasabi.json.gz` | CoinJoin detection | Wasabi 1.x source code (the coordinator's fee address) |
| `court.json.gz` | Service stop at exchange accounts; no stop at the defendants' own addresses | Two US forfeiture complaints |
| `bitfinex.json.gz` | Busy-wallet detection, hot and cold | Bitfinex's own wallet list |
| `bitfinex-accounts.json.gz` | Busy-wallet detection on Ethereum and Tron, hot and cold | The same list, its Ethereum and Tron lines |
| `court-accounts.json.gz` | Service stop at Ethereum exchange accounts | The two complaints above and a 2025 complaint |
| `baseline.json` | All | Each row's errors and decided cases (k of n) as of the last release (ADR-0035 B.5) |

Bitcoin chain data was read from two independent operators of the Esplora API,
mempool.space and blockstream.info (free, no key; `docs/DATA_SOURCES.md`). A transaction, a
transaction's spends or an address's confirmed counts were used only where both gave the same;
a case where they differed is left out with the reason. Ethereum and Tron data (ADR-0035 B.7)
was read through the app's own reader, as a trace reads it (Ethereum: Alchemy, the user's free
key; Tron: Tronscan and TronGrid, no key), and checked by "Verify facts" against another
operator (Ethereum: Infura, the user's free key, and publicnode; Tron: TronGrid's own lists and
Tronscan); a case with any fact found wrong is left out with the finding, and what could not be
confirmed is kept with the case. Keys are read from `CT_ALCHEMY_KEY` and `CT_INFURA_KEY` and are
in no file here. Labels are off: no label pack is read when the rows are measured or recomputed.

## 1. Wasabi 1.x coordinator (`wasabi.json.gz`)

**Documents.** The source code of Wasabi Wallet (repository zkSNACKs/WalletWasabi), read at
release tags through `raw.githubusercontent.com` (commit dates read from the repository with
git's own protocol). The builder pins each file by its SHA-256 and checks the line it relies on
(`cargo run -p ct-verify --example error_rates -- wasabi-sources` checks them again and writes
them into the corpus without touching its chain data):

| Id | File at commit | Release | Commit date | SHA-256 |
|---|---|---|---|---|
| `wasabi-v0.7.0-constants` | [`WalletWasabi/Helpers/Constants.cs` at 3fe805f5](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/3fe805f54f41758ab75894c1528d9dff1ef486c6/WalletWasabi/Helpers/Constants.cs) | v0.7.0 | 2018-07-09 | `d65bd5cd06b6935c802667585551f8c6556b148bfb6f232240809d83f68b03ee` |
| `wasabi-v0.7.0-ccjround` | [`WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs` at 3fe805f5](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/3fe805f54f41758ab75894c1528d9dff1ef486c6/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs) | v0.7.0 | 2018-07-09 | `430592dcad7566b07c5c0059b564b5e95e6de5d3d6016ce5088620816df5bd51` |
| `wasabi-v1.0-constants` | [`WalletWasabi/Helpers/Constants.cs` at 3a71200c](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/3a71200c7de850d7ba9ce0ead8b3e9ee4617a540/WalletWasabi/Helpers/Constants.cs) | v1.0 | 2018-10-31 | `5d5fe707cb24ad13573875e03ff55dd6b604d190724461adcc411640c6553594` |
| `wasabi-v1.0-ccjround` | [`WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs` at 3a71200c](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/3a71200c7de850d7ba9ce0ead8b3e9ee4617a540/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs) | v1.0 | 2018-10-31 | `aa7b5b5f09b3b47e7704cb275d7aa73ba86c46203ffae134d945722c2046da71` |
| `wasabi-v1.1.6-constants` | [`WalletWasabi/Helpers/Constants.cs` at 664ca730](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/664ca730f39a96d6ef1058178d3cf056aeb73cd0/WalletWasabi/Helpers/Constants.cs) | v1.1.6 | 2019-07-07 | `a9d1847e530204acfd2e276f3205c9ec7b4e2ae849024b7a8af4e051d314e766` |
| `wasabi-v1.1.6-ccjround` | [`WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs` at 664ca730](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/664ca730f39a96d6ef1058178d3cf056aeb73cd0/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs) | v1.1.6 | 2019-07-07 | `8381de214ad875bc0de51e5c95cdb6216ad12cecad9b5aa14a22a5a5926a72ab` |
| `wasabi-v1.1.7-constants` | [`WalletWasabi/Helpers/Constants.cs` at 073e381b](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/073e381bb3212269baec1396381c8e094f8bc131/WalletWasabi/Helpers/Constants.cs) | v1.1.7 | 2019-09-11 | `57835fd9c11879a85937cd939f2aad0055c276433592942509a2ce7ddf4611a2` |
| `wasabi-v1.1.9-ccjround` | [`WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs` at d0b62b08](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/d0b62b08c3b55bf4ae8adfea302d0861da3cbe49/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs) | v1.1.9 | 2019-09-13 | `1878b0e014820d5ffb137289edb9e0369b6dd4010317653b362e3bf00f1de584` |
| `wasabi-v1.1.10.3-constants` | [`WalletWasabi/Helpers/Constants.cs` at d018d827](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/d018d8278356a57049c9114ed61c82bc9ebb7268/WalletWasabi/Helpers/Constants.cs) | v1.1.10.3 | 2020-03-03 | `e002d866df6a70f4fd1af8ca9e1b171a2ed83e6498144a1591278f5aacfc1870` |
| `wasabi-v1.1.11-constants` | [`WalletWasabi/Helpers/Constants.cs` at c4e33024](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/c4e330245bc1cfada1f9a68ea53ead2bda175362/WalletWasabi/Helpers/Constants.cs) | v1.1.11 | 2020-04-05 | `56f29f8967d0943c3bcb2ca800f1f4f13d69e21f9c9a9dac7ada8af51ea17802` |
| `wasabi-v1.1.11-coordinatorround` | [`WalletWasabi/CoinJoin/Coordinator/Rounds/CoordinatorRound.cs` at c4e33024](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/c4e330245bc1cfada1f9a68ea53ead2bda175362/WalletWasabi/CoinJoin/Coordinator/Rounds/CoordinatorRound.cs) | v1.1.11 | 2020-04-05 | `6b63b32d344b9fbe0ed8569854abdd7c53749ed40c5f7ad75098350052588375` |
| `wasabi-v1.1.13.1-constants` | [`WalletWasabi/Helpers/Constants.cs` at 22704fff](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/22704fff005f1f7336fb9249e24393f614352f1d/WalletWasabi/Helpers/Constants.cs) | v1.1.13.1 | 2022-03-21 | `cd4556a2c76273f6e60d94641b3f9935ac5ea820d2fa9d750868752b77b089e1` |
| `wasabi-v1.1.13.1-coordinatorround` | [`WalletWasabi/CoinJoin/Coordinator/Rounds/CoordinatorRound.cs` at 22704fff](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/22704fff005f1f7336fb9249e24393f614352f1d/WalletWasabi/CoinJoin/Coordinator/Rounds/CoordinatorRound.cs) | v1.1.13.1 | 2022-03-21 | `353bf10009d27b0f476192fc2f96cd1a69ffb5a12eaea7afcc086cc6a23f8433` |

**Licence class (ADR-0008).** Data published by the entity itself, in its own repository
under the MIT licence ([`LICENSE.md` at d0b62b08](https://raw.githubusercontent.com/zkSNACKs/WalletWasabi/d0b62b08c3b55bf4ae8adfea302d0861da3cbe49/LICENSE.md),
"Copyright (c) 2019 zkSNACKs"). Only two addresses (facts) are taken from it.

**What it says.** `Constants.cs` declares `MainNetCoordinatorAddress`, returned by
`GetCoordinatorAddress(Network)`: `bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew` in every tag
read from v0.7.0 (2018-07-09) to v1.1.6 (v0.7.0, 0.7.2, 0.8.0, v0.9.1, v0.9.4 and the 13 from
v1.0 to v1.1.6), `bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw` in the 9 from v1.1.7 to
v1.1.10.3. In v1.1.11 and in v1.1.13.1, the last 1.x release, the constant is gone (the builder
checks that neither pinned file names a coordinator address): `FallBackCoordinatorExtPubKey`,
an extended public key, takes its place, and the round code pays the coordinator at a script
derived from it, a new one each round: v1.1.11's `CoordinatorRound.cs` takes
`RoundConfig.GetNextCleanCoordinatorScript()` (line 301), pays the fee there (lines 388–390)
and marks it used (lines 405–407); v1.1.13.1's derives it the same way
(`RoundConfig.DeriveCoordinatorScript(derivationIndex)`). The pinned files are the first and
last tag read naming each address, the round code of the first address's era at its first tag
read, at v1.0 and at its last tag, the round code of a release naming the second address, and
the first and last 1.x tags naming the extended key, with their round code.
The round code builds each round's transaction and pays the coordinator's address any
denomination output a participant registered but did not claim, and the coordinator's fee when
it is above 0.0003 BTC: v0.7.0 lines 261 and 297–299, v1.0 lines 264 and 302–304, v1.1.6 lines
318 and 396–398, v1.1.9 lines 319 and 397–399. Wasabi 2.x (WabiSabi) source was not read.

**Population.** Every confirmed transaction in the two addresses' histories (mempool.space's
history list, and its paged history beyond the newest 5,000), with the net value to the
address; the count must equal the transaction count both hosts give, and the values must add up
to what both say was received less spent. A transaction is in the population when it has an
output to the fee address (the coordinator's own spends of its fees, which pay neither address,
are kept in the file but are not rounds by this source). Cases are drawn in the order of
SHA-256(`chaintrail/error-rates/v1/wasabi/<txid>`) until 400 are admitted (ADR-0035 B.2); a
drawn transaction is left out only when the two hosts differ on it. The chain was read on
2026-12-10; the source files were checked again on the same day when the v0.7.0, v1.0, v1.1.6
and v1.1.13.1 files were added (no chain data changed).

**Why it is independent of the heuristic.** The CoinJoin rule (§3.3) reads output values,
their counts and the input addresses; it never looks at this address, and labels (which
include a fee-address pack) are off.

**Not held out.** The rule was tuned on this family: its Wasabi 1.x clause (several groups of
equal outputs count as mixed outputs; `n_out <= 2 * repeated + 1` in
`crates/ct-heuristics/src/btc/coinjoin.rs`) was added in commit 62e3626 (2026-11-27) after a
Wasabi 1.x round paying the first address (`253d7fce…4208`, block 593,826, the fixture
`coinjoin_wasabi1_161out`; in the population, not drawn) was read as a batch payout. With the
clause reverted to `n_out <= 2 * equal_count + 1`, 187 of the 400 cases are missed, each read as
a batch payout (measured 2026-12-10). The row is a regression check on the family the rule was
tuned on, not a held-out error rate (ADR-0035 B.6).

**Limits.** The source says the coordinator's rounds pay the address, not that nothing else
does: anyone can send to it, and such a payment would be counted as a missed round (every miss
is listed in TRACING.md so it can be checked). Rounds with a fee of 0.0003 BTC or less and no
unclaimed output pay nothing there and are missing from the population. The first address was
paid from block 532,660 (19 July 2018), before the v1.0 tag (2018-10-31) and ten days after
v0.7.0, the earliest tag read, which already names it; the last payment to the second is in
block 615,415 (31 January 2020). The second address was paid before any release read names
it: once in block 591,419 (23 August 2019), then regularly from block 593,841, while v1.1.7,
the first release read that names it, is dated 2019-09-11; 4 admitted cases are dated before
that, from 8 September 2019 (TRACING.md says so). The source does not say when the coordinator switched; the
transactions are in the population because they pay the address the next release names. One coordinator and one implementation: nothing here says how
other CoinJoin implementations are detected.

## 2. Forfeiture complaints (`court.json.gz`)

**Documents.** Published by the US Department of Justice (Office of Public Affairs) with its
press releases:

| Id | Document | Filed | URL | SHA-256 |
|---|---|---|---|---|
| `1:20-cv-00606` | Verified complaint for forfeiture in rem, *United States v. 113 Virtual Currency Accounts*, D.D.C. (38 pages) | 2020-03-02 | <https://www.justice.gov/opa/press-release/file/1253491/download> | `1a6b6c8e2da546a5a5bb20d3d1510517bc8c9d7be39c6f6e0ac74b0734da96fc` |
| `1:20-cv-02396` | Verified complaint for forfeiture in rem, *United States v. 280 Virtual Currency Accounts*, D.D.C. (30 pages) | 2020-08-27 | <https://www.justice.gov/opa/press-release/file/1310421/dl> | `ae493b3bf4181e24ed14a19278046f18f5fd14dd9e801d8cf9679d414427a906` |

**Licence class (ADR-0008).** Government and court publications (works of the US government).
Only addresses and what the complaints say about them are used; no personal information.

**What they say.** Attachment A of each lists the Defendant Properties ("Funds associated with
the following virtual currency addresses and accounts"), 113 and 280 entries; the builder reads
it with `pdftotext -layout` and stops unless it finds exactly that many, numbered in order. The
body says what each property is; the builder's `SAID` table maps every numbered range to its
paragraph, with the paragraph's words, and every Bitcoin address must fall in a range or the
run stops. Three classes:

- **Accounts at an exchange** (a trace should stop): 1:20-cv-00606 ¶¶ 35–36, 39–41, 44, 66,
  71, 83, 85, 89 (VCE1–VCE12; the Bitcoin addresses among them are DP50, 55, 57–61, 65, 66,
  68, 69, 71–80, 84 and 98–112: 37), and 1:20-cv-02396 ¶ 34 (DP4, "held within Target Actor
  1's account at Exchange 4"). DP4 is left out with the reason: the deposits ¶34 describes were
  Tether ("These two deposits were in a different cryptocurrency, Tether ("USDT")."), which at a
  Bitcoin address moves on the Omni Layer; the bitcoin the address ever received, 40,126 sats
  in 5 outputs, are small payments such as fee top-ups, not a deposit the complaint describes.
- **The defendants' own** (a trace should not stop), only where the complaint uses words of
  ownership or control: 1:20-cv-00606 ¶¶ 88–89 (DP1–34 and DP91: "To further connect these
  clusters and illustrate the common ownership …"; "From these 18 clusters, the subjects began
  to layer with peel chains and mix the BTC") and 1:20-cv-02396 ¶¶ 43–44 (DP8–23: cluster 1BHnp,
  to which Target Actor 1 sent his withdrawals, and DP23, "further illustrating common
  ownership"): 51 Bitcoin addresses (35 and 16).
- **Connected only** (left out: the complaint does not say whose they are, so there is no
  truth for a stop or for no stop): 1:20-cv-00606 ¶46 (DP35–43, peel-chain addresses that
  "maintained a balance of BTC traceable to the theft"); 1:20-cv-02396 ¶47 (DP24, "has
  transacted with cluster 1BHnp"), ¶54 (DP131–163, "withdrawn to four BTC clusters"), ¶¶56–57
  (DP166–168, a cluster two accounts sent to) and ¶61 (DP172–280, "connected via cluster
  1LEvp"): 155 Bitcoin addresses (9 and 146). The first version of this set counted them as
  the defendants' own; an audit found that the complaints do not say so.

The other 149 properties are not Bitcoin addresses (exchange user and account numbers,
Ethereum addresses, one Litecoin address, exchange transaction and order identifiers). The
corpus holds every property with its class, exchange and quoted words.

**Documented transfers.** 1:20-cv-00606 ¶44 gives the time (UTC) and amount of transfers into
five of the account addresses. Its times are not always the blocks': most match the block's
minute, but the 20 BTC "At 2:12 am" on 15 July 2018 to DP68 is in a block of 02:25 (it spends
the 196 BTC that ¶44 says went to Address L at 2:12), and the 80-address transfer
"at 3:35 am" on 11 July in one of 03:45 (golden `lazarus-2018-regather`). The builder takes the
receipt paying exactly the amount, without spending from the address, in a block from the
stated minute to 30 minutes later (`DOCUMENTED_MINUTES`), and only when exactly one does. A
case is traced from the first transfer ¶44 documents into its address: DP59 (20 BTC, 12 July
2018 01:00; the first of two), DP68 (30 BTC, 12 July 2018 01:00; the first of six), DP57 (30
BTC, 14 July 2018 00:59), DP58 (35 BTC, 16 July 2018 03:29). The fifth, "25 BTC ... to an
account at VCE5 (Defendant Property 65)" at 01:40 on 14 July 2018, is not among DP65's receipts
(the only 25 BTC payment in that window went to DP68's address, `c317a9b7…`, which spends the
290 BTC that ¶44 says went to Address I; DP65 received 9.9 BTC in another transaction of the
same block), so DP65's receipt is chosen by the fixed rule and the case says why. The other
documented transfers (DP59's second, DP68's second to sixth, and the 25 BTC documented into
DP65 that the chain shows paid to DP68's address) are traced the same way, each from its own
transfer, and kept in the corpus beside the cases (`transfers`); the section reports each
outcome, but they are not counted in n, as a case is an address. (The cases were first found
by the exact minute; the builder checks that the window finds the same first transfers, and
stops otherwise.)

**Population and cases.** Every Defendant Property of both documents. A property is a case
when it is a Bitcoin address of the account or own class that was used and spent from;
otherwise it is left out with the reason (not a Bitcoin address; connected only; DP4's reason;
never used; never spent; none of its first 40 receipts spent; the two hosts disagreeing). For
each case a receipt R of the address is chosen: the documented transfer above, else by a fixed
rule (among the address's first 40 receipts, oldest first, that pay it without spending from it
and whose coin there was spent and confirmed: the oldest where that coin is R's largest output,
else the oldest). The address is reached one transaction in, never as the trace's start: the
trace starts at the coin R spends as its largest input (`Seed::Output`; the first of equal
ones), so R is its first transaction and the coin R paid to the address is followed into the
transaction S that spent it. Settings: the app's defaults (`TraceConfig::default()`) except at
most 2 hops (`corpus::court_config`), labels off. The trace was recorded through the engine from
both hosts, every fact it read was read again from each host and had to agree, and its replay
from the recording had to give the same report.

**Receipt survey.** For each exchange account, every receipt among its first 40 (the ones
the fixed rule looks at) that pays it without spending from it is listed with the
transactions that spent its coins there, read from both hosts (a receipt whose coins there
are not all spent in confirmed transactions, or on which the hosts differ, is listed with
the reason). The spending transactions are in the corpus, so the test classifies them with
the heuristics being shipped and says, by shape alone, how many of those receipts would stop
and at how many addresses the result depends on the receipt traced. Shape alone is an upper
bound on the engine's stops: the dormancy, post-mix and regathering rules, which need more
reads, can only follow a sweep on.

**Why it is independent of the heuristic.** The complaints rest on the investigation
(exchange account information, the path of the stolen funds); the service rules read only an
address's activity and the shape of the transaction that spent the coin.

**Not held out.** Rules were added to the engine from 1:20-cv-00606 before this measurement
(commit e302ee1, 2026-11-28): the service-spend clause (§3.3a; its test transaction
`dd35bce5…`, fixture `service_spend_155in_17out`, is the one that spent the second transfer
¶44 documents into DP68), the regathering rule (made for the subjects' own 79-address transfer
to Address B), the listed-holder rule and peel-chain steps outside the hop limit and the
budget; the golden cases `lazarus-2018-peel-chain` and `lazarus-2018-regather` hold
transactions paying DP57–61, 68 and 69. Both court rows say so, with what turning each rule
off did (measured on 2026-12-10 by replaying the corpus with one rule off at a time). They are
not held-out error rates for those rules (ADR-0035 B.6).

**Entities.** The entity of the account row is the exchange, whose wallet spends a deposit (S
is its transaction); of the own row, the defendants. The exchanges are pseudonyms per document
(VCE1–VCE12 in one, Exchange 1–13 in the other), so one exchange can be counted twice: the
upper bound counts each document's pseudonyms apart, the lower bound counts another
document's with the largest group. Holders are not entities (they decide which coins reach an
address, not how the exchange spends them), but the section says how the cases cluster by
holder too: ¶98 says two individuals the complaint names maintained DP55–62, 65–80 and 83–84,
and ¶41 that the account at VCE2 was linked to the one at VCE4.

**Limits.** Allegations in complaints, not findings. They describe the addresses when the
laundered funds passed, not necessarily when a receipt chosen by the fixed rule arrived. All
the addresses concern laundering for the same North Korean actors in 2018–2019: these are not
typical deposits or typical wallets. The defendants' clusters were partly found by
common-input ownership (§3.1), which the service rules do not use. With labels on (the app's
default), 20 of the 37 account addresses (none of the 44 decided own ones) are in the built-in
sanction packs (`ofac-sdn` and `gs-lazarus-ofac`, each listing all 20), and the engine treats
them as a listed person's: followed through without the activity check; a transaction where
such addresses are at least half of the input addresses is followed as that wallet's own; one
where they are fewer than half stops by its shape as before, a sweep from 20 addresses instead
of 50 when a sanctioned person's address is among them (TRACING.md §2, §3.3a). They would not
simply stop by label. The rows, with labels off, do not measure that; the section names the
decisions those rules would change, by the rules, as the corpus holds only what the traces
with labels off read and cannot replay them.

## 3. Bitfinex wallet list (`bitfinex.json.gz`)

**Document.** [`wallets.txt` in bitfinexcom/pub at 83d06bdb](https://raw.githubusercontent.com/bitfinexcom/pub/83d06bdb5f5a2ce05d5ba2db5a426dd44c9f5128/wallets.txt)
(the repository's latest commit, 2022-12-12, "Updated BSV cold wallet"; 9,406 bytes;
SHA-256 `1ffb55547342927abf5a6bc5486b8842342f90e9b598489cdf65199fbaa55a55`); read 2026-12-10.

**Licence class (ADR-0008).** Data published by the entity itself (like a proof-of-reserves
list). The repository has no licence file; only addresses and Bitfinex's own description of
them (facts) are used. The same list is the source of the built-in `gs-bitfinex-reserves`
label pack (`data/labels/SOURCES.md`), which is off here.

**What it says.** One line per wallet, `<address> - <label>`, the label naming the chain and
"hot" or "cold". On the Bitcoin chain: `1Kr6QSydW9bFQG1mXiPNNu6WpJGmUa9i1g` (BTC hot wallet),
`3JZq4atUahhuA9rLhXLMhhTo133J9rF97j` and
`bc1qgdjqv0av3q56jvd82tkdjpy7gdp9ut8tlqmgrpmv24sq90ecnvqqjwvw97` (BTC cold wallets),
`1KYiKJEfdJtap9QX2v9BXJMpz2SfU4pgZw` (Tether USDt, Omni Protocol, hot),
`1BzjoD8rMvCjTDHhc7mUzG3ZB7idTjfW6U` (Omni hot) and `191GkfPrxGuwdt5xsx3YXrVYVB8BT2FUx2`
(Omni cold); Omni Layer tokens move in Bitcoin transactions, so these are Bitcoin addresses
with Bitcoin activity.

**Population and cases.** Every line of the list. A line is a case when its label is
bitcoin ("BTC …") or Omni Layer and says hot or cold, its address is a Bitcoin address, and
both hosts give the same confirmed counts (read again up to four times while a busy wallet
moves); other chains (Bitcoin Cash, Bitcoin SV and Liquid among them, some with addresses that
look like Bitcoin's) are left out with their label.

**Why it is independent of the heuristic.** The busy rule reads only an address's counts;
the list is Bitfinex's statement of which wallets are its own.

**Limits.** The exchange's own unaudited statement, as of 2022-12-12: a wallet can have been
retired since, and the counts run to the date read. One exchange; its practice (few, very busy
hot wallets; cold wallets that move rarely) need not be another's.

## 4. Bitfinex's Ethereum and Tron wallets (`bitfinex-accounts.json.gz`)

**Document.** The same pinned `wallets.txt` as §3.

**Population and cases.** Every line of the list. A line is a case when its label names
Ethereum ("ETH/ERC20 …": ether and its tokens) or Tron ("Tron TRX/TRC10/TRC20 …") and says
hot or cold, and its address is one on that chain. Lines on the Bitcoin chain are left out
here (they are §3's cases); other chains (Ethereum Classic and Polygon among them, with
addresses that look like Ethereum's) with their label. For each case the chain tip is read,
then the address's summary through the app's reader (`AccountProvider::account`: its counts of
transactions and token transfers, in the bands the busy rule uses: "at least 10,000" is all
the reader counts), and "Verify facts" checks it: whether the address is a contract, and its
busy-wallet band (Tron: TronGrid's own lists count it again; Ethereum: no second source counts
what an address received, so Infura's and publicnode's nonce, what it sent, is a lower bound
that can confirm a band but not that it stayed below the next one).

**Why it is independent of the heuristic.** As §3: the rule reads only counts.

**Limits.** As §3; and on Ethereum a "not busy" count is confirmed only from below.

## 5. Ethereum exchange accounts in complaints (`court-accounts.json.gz`)

**Documents.** The two complaints of §2 (their properties as `court.json.gz` holds them,
with their class, exchange and words), and:

| Id | Document | Dated | URL | SHA-256 |
|---|---|---|---|---|
| `1:25-cv-01907` | Verified complaint for forfeiture in rem, *United States v. Approximately 225,364,961 USDT*, D.D.C. (75 pages) | 2025-06-18 | <https://www.justice.gov/usao-dc/media/1403996/dl> | `2134aba63aa003b2574401bb7ba94c10fa54970e82131baa747cdba0ebc8ae0b` |

**Licence class (ADR-0008).** As §2: works of the US government; only addresses and what the
complaints say of them.

**What they say.** 1:20-cv-00606 ¶89: "Some of the accounts that received the stolen ETH …
are held at various virtual currency exchanges, including VCE 4 (Defendant Properties 92-97),
VCE10 (Defendant Properties 44-49), VCE11 (Defendant Properties 85-90)"; ¶39 (DP63, an account
at VCE1 that "received approximately 112.047 ETH"), ¶83 (DP82, "an account at another
exchange"), ¶85 (DP113, "approximately 5 ETH was deposited into an account at … VCE9 … on
December 4, 2019") and ¶40 (DP51, part of the account at VCE3). 1:20-cv-02396 ¶¶28–31 (DP2
and DP3, the account at Exchange 4 that received the PXG and IHT deposits the ¶31 table
times), ¶35 (DP6, an account at Exchange 6 that received YEE and three other tokens on July 2,
2019) and ¶58 (DP169, "another account … at Exchange 11" that received 144,363.89 USDT).
1:25-cv-01907 ¶¶178–186: five OKX accounts, each "received deposits totaling …
USDT into deposit address 0x…" in a period it gives; the other seven Ethereum addresses it
prints in full are withdrawal destinations, consolidation addresses and a scam's initial
deposit address, which it does not say are anyone's account (connected only). The builder
checks that the complaint prints exactly the twelve addresses its table lists, and the words
of each account's paragraph.

**Population and cases.** Every Ethereum address the three complaints print in full. An
account address D is a case when a trace reaches it as below and every fact the trace read
passes "Verify facts"; otherwise it is left out with the reason. The asset is the one the
complaint names (ether, or the token whose symbol it names, the only contract of that symbol
D received); DP51's paragraph names none, so the asset of D's oldest receipt. R, a receipt of
D: the transfer the complaint documents, where it gives the amount and date and exactly one
receipt of that amount (at the complaint's precision) falls on that date or the next (UTC: the
complaints do not give a time zone); else the oldest receipt in the period the complaint gives;
else the oldest. R's sender X is where the trace starts, from the last transfer of the asset into
X in a block before R's: R is the trace's first hop, so D is reached one transfer in and is never
the trace's start (which is followed whatever it is). Settings: the app's defaults
(`AccountTraceConfig::default()`: pro-rata, the address checks on) except at most 2 hops
(`corpus::COURT_ACCOUNT_MAX_HOPS`) and as of the tip read when the corpus was built, less 64
blocks; labels off. Each trace is recorded and must replay from its recording to the same
report.

**Why it is independent of the heuristic.** The complaints rest on the exchanges' records;
the deposit-address rule reads only the address's payments and its destination's counts.

**Not held out.** No engine rule was made from these Ethereum addresses; the deposit-address
rule (§4.1) follows Victor (FC 2020). The golden cases of 1:20-cv-00606 are Bitcoin.

**Limits.** Allegations, not findings; laundering accounts of 2018–2019 and 2022–2023, not
typical deposits. Pseudonyms in the 2020 complaints (VCE1–12, Exchange 1–13) may name the same
exchange as each other or as OKX. The documented transfer is found on its date or the next,
not by its time.

## 6. Baseline (`baseline.json`)

The errors (k) and the decided cases (n) of every row as of the last release (ADR-0035 B.5).
The test fails when a row's errors rise above the baseline's or its decided cases fall below
it, unless that row's `accepted_adr` is an ADR (a file directly under `docs/decisions/`) whose
status line says Accepted and whose text states "`<id>`: k of n" exactly once; the row then
passes with at most k errors and at least n decided cases, and fails beyond them.
TRACING.md's section prints the baseline it was compared against, with what a cited ADR
allows, so raising the baseline shows in the same diff as the rows. Lower errors and more
cases pass; the baseline is updated at a release, in the release's commit.
