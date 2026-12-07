# 0020: Optional TronGrid and Tronscan keys

**Status:** Accepted (2026-12-07).

## Context
Tron traces read from api.trongrid.io and ask apilist.tronscanapi.com for address facts and
block heights; "Verify facts" checks Tron against TronGrid's node API and Tronscan
(ADR-0015). All of it works without a key, but without one both services limit requests by
IP address, so the client paces itself to about 2 requests a second (TronGrid) and 1
(Tronscan), and long Tron traces and their checks are slow. Both offer free keys. The owner
decided (2026-12-07) to add both, as part of setting the program up, like the Etherscan and
Alchemy keys.

## Decision
1. **Both keys are optional.** Tron keeps working without them, exactly as before; a key
   only raises the services' limits. Settings has two sections, "TronGrid key (optional:
   faster Tron)" and "Tronscan key (optional: faster Tron checks)"; the CLI reads
   `CT_TRONGRID_KEY` and `CT_TRONSCAN_KEY`, else the keys saved in the app.
2. **A key goes only to its own host, in a header**: `TRON-PRO-API-KEY`, which both read
   (a made-up key: HTTP 401 `{"Error":"ApiKey not exists"}` from both, checked 2026-12-07).
   The shared HTTP client holds the keys by host (`ct_providers::HostKeys`), so every reader
   (the trace's TronGrid and Tronscan readers, the verifier's own Tron code) sends them
   without each being told, and a key saved in Settings applies at once. A key is never in
   a URL, so it cannot reach a cache key, a recording, an error or a log; an error body is
   scrubbed of it all the same.
3. **A keyed host has its own pace** (`KEYED_HOST_INTERVALS`), measured with real free keys
   (DATA_SOURCES.md), since neither service publishes fixed numbers ("do not hard-code fixed
   limits"): 400 ms for TronGrid, 250 ms for Tronscan. A key asked too fast is locked out for
   a while (TronGrid 30 s above about 3 a second, Tronscan 17 s above 5), so the paces stay
   below; a refusal still slows the client down by itself (HTTP 429), and its retries outlast
   a lockout.
4. **A key is tried before it is kept** (TronGrid: `/wallet/getnowblock`; Tronscan:
   `/api/block?limit=1`): a refused key is not saved; one that cannot be tried now is, and
   the result says so. A saved key the service later refuses fails the request with "the
   saved API key was refused", never silently.
5. **Sources and checks are unchanged**: the same endpoints, the same independence (TronGrid's
   node API and lists are one operator, Tronscan another; the keys change neither).

## Consequences
- Tron traces and their verification are faster for users who add the keys (verifying the
  SDNY golden case, 1,170 transactions: 2,019 s without keys, 1,292 s with both, 2026-12-07;
  all facts agreed either way); nothing changes for those who do not. The gain is mostly
  Tronscan's: TronGrid's free key allows little more than keyless use (about 3 a second).
- Settings now offers four keys: two needed for Ethereum (Etherscan; Alchemy to verify) and
  two optional for Tron.
- The keys are stored like the others (`settings.json`, readable by its owner only, never
  sent to the UI, reports, exports or logs).
- **TronGrid's terms** (supplied by the owner, 2026-12-07; DATA_SOURCES.md): the API is meant
  for this use (its scraping ban covers website content); limits must not be got around nor
  the service overloaded, so the app paces itself under the key's limit and slows down when
  refused; keys are confidential and must not be resold or shared, so ChainTrail never ships a
  built-in or shared key (each user adds their own; keys never go in fixtures, tests or
  commits); no attribution; data may be incomplete or inaccurate, hence the cross-check
  against Tronscan; fees for paid plans only, and limits may change, so `KEYED_HOST_INTERVALS`
  may need updating; Singapore law, SIAC arbitration; no countries excluded. A key's own
  settings page may adjust its rate limit and quota; its User-Agent, request-API and
  contract-address allowlists and JWT must stay off, or the app's requests are refused
  (Settings says so).
- **Tronscan's terms** (supplied by the owner, 2026-12-07; last revised 2018-09-21; general
  site terms, nothing on API keys): no ban on API or automated use, no rate rules, no
  attribution; section 2.d excludes citizens and residents of mainland China, Taiwan, Hong
  Kong, the United States and Singapore, sanctioned parties and anyone under 18 (Settings asks
  users to check, with or without a key); section 3.b makes its name and logo trademarks (it
  is named in plain text, its logo never used); section 7 gives no accuracy warranty (it is a
  cross-check, never trusted alone); the service may be suspended or changed without notice;
  California law.
