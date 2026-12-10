# 0024: Contract and method names from Sourcify; activity counts checked by Infura's nonce

**Status:** Accepted (2026-12-08, the owner's decision after the live checks in DATA_SOURCES.md,
"Candidates for Ethereum activity counts and contract names"). Changes ADR-0023 (contract names,
what Infura checks) and TRACING.md §4 (smart-contract wallets).

## Context
Since ADR-0023 Ethereum is read from Alchemy and verified against Infura. Two things were lost
with Etherscan:

- **Contract names.** Etherscan gave the name in a contract's verified source. Alchemy has
  none (its token metadata is a token's own name, which any contract can set). Leads read
  "Sent to a contract (not identified)", and the rule that follows Safe multisig wallets
  (TRACING.md §4) matched on Etherscan's names (`GnosisSafeProxy`, `SafeProxy`).
- **Method names.** Etherscan decoded the function a transaction called; now only its
  4-byte selector is shown (`0xa9059cbb`).
- **Activity counts.** Alchemy counts an address's activity for the busy-wallet check, and no
  other free source could count it, so every Ethereum "Verify facts" left the check as a gap.

Checked live (2026-12-08): Sourcify (sourcify.dev, no key) named all 12 well-known contracts
tried; its names come from source it recompiled and matched to the chain's code. It also
runs the 4-byte signature database (openchain's, which it took over, with 4byte.directory's
data). Its code is MIT; its whole database is exported daily for anyone; no licence is stated
for the data and no rate limit is published. Infura's nonce at the trace's tip confirmed the
"at least 10,000 transactions" band of all three busy wallets in the golden cases; Blockscout's
counts proved unreliable, Moralis has no free plan, Ethplorer's free key gives no counts, and
counting token transfers with Infura's `eth_getLogs` is impractical.

## Decision
1. **Contract names from Sourcify** (`ct_providers::Sourcify`, `https://sourcify.dev/server/v2`,
   no key). The reader asks Sourcify for every Ethereum contract it reads facts about and keeps
   the name of a full or partial match (`compilation.name`) in `AccountSummary::contract_name`,
   with `contract_name_source = "sourcify.dev"`. Alchemy's token names are no longer used as
   contract names. A contract Sourcify does not have stays unnamed; if Sourcify cannot be
   reached the name is left out and the trace goes on (a name never decides an amount). Names
   are looked up live and cached like other address facts, never bundled with the app, since
   Sourcify states no data licence.
2. **Contract code hash.** The reader keeps the Keccak-256 hash of a contract's code
   (`AccountSummary::code_hash`, from the node's `eth_getCode`), a fact any node can confirm.
3. **Safe wallets by their code.** A contract is followed as a Safe multisig wallet when its
   code hash is that of a Safe proxy (v1.0.0, v1.1.1, v1.3.0, v1.4.1: the proxies each official
   factory creates have identical code, hashes checked on mainnet). Etherscan's names still
   count for traces recorded before this decision; Sourcify's own names are not used here
   (a Safe 1.1.1 proxy's source calls it `Proxy`, too common a name).
4. **Method names**, shown with transactions only (they decide nothing in a trace):
   - the called contract's verified ABI on Sourcify has the selector: its function is a
     **fact** about that code (shown as the name, e.g. `transfer`);
   - the called contract is a proxy (Sourcify's `proxyResolution`) whose current
     implementation's verified ABI has it, or the signature database (spam filtered) has it:
     an **inference**, shown as "probably `name`" with the basis, and how many other names
     share the selector;
   - otherwise the selector alone.
5. **"Verify facts" checks**:
   - **Activity counts by Infura's nonce** at the trace's tip (archive): the transactions an
     address had sent are a lower bound of its activity. When that bound reaches the busy-wallet
     band the trace recorded, the band is confirmed; when it exceeds it, the record is
     contradicted (not verified); a contract (its nonce counts the contracts it created) or a
     band above the bound is a stated gap per address. An address recorded below 1,000 whose
     sent count is also below 1,000 is reported as a note ("received transactions are not
     counted"): no inference rests on that count, it can only have missed one.
   - **Code hashes** against Infura's `eth_getCode` at the tip: a different hash is wrong.
   - **Contract names**: the verifier asks Sourcify itself (its own request and parsing code)
     and compares the code Sourcify matched with Infura's code at the address. Same code and
     name: a note, since the name has one source; a different name is wrong; a name Sourcify no
     longer has, or code that differs, is not verified.
   - Traces recorded before this decision keep their names unchecked, as before.

**Amendment (2026-12-09).** A contract that is not a contract wallet ends the trace whatever
its activity, so no inference rests on its counts. Where that rests on its recorded code hash
(read again in the same run; a hash that differs is itself not verified), its counts are a
note ("nothing rests on it"), not a gap, and a trace whose only uncounted addresses are such
contracts has no activity gap. A contract recorded without its code hash (before this
decision, or on Tron) is a wallet or not by a name nothing checks, so its counts stay a gap,
as do a contract wallet's, which decide the busy-wallet check. Found when a trace that starts
at Hop's bridge failed verification on the bridge's count alone.

## Consequences
- Leads, swaps and address views name verified contracts again, with a stronger basis than
  Etherscan's (a reproducible recompile). Unverified contracts stay "not identified".
- Each address read makes one more request (to Sourcify); a transaction view makes one or two
  (the called contract's ABI, else the signature database).
- The contract addresses a trace touches are sent to Sourcify (DATA_SOURCES.md, "Privacy").
- Most Ethereum verifications can now pass in full; busy contract wallets and wallets that
  mostly receive remain stated gaps (other busy contracts: a note, amendment above).
- Sourcify's data has no stated licence: if one appears that the app cannot follow, names go
  back to "not identified" with no other change.
