//! Build the corpus of the measured error rates (ADR-0035 Part B): read each truth source,
//! list its whole population, draw the cases in a fixed order, and read every chain fact a case
//! is decided on from both mempool.space and blockstream.info, refusing a case where they
//! disagree (B.4). No keys: Bitcoin only.
//!
//! ```sh
//! cargo run -p ct-verify --example error_rates -- wasabi     # CoinJoin detection (about 15 min)
//! cargo run -p ct-verify --example error_rates -- wasabi-sources   # the pinned source files only
//! cargo run -p ct-verify --example error_rates -- court      # service stops (an hour or more; needs pdftotext)
//! cargo run -p ct-verify --example error_rates -- bitfinex   # busy wallets (1 min)
//! CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo run -p ct-verify --example error_rates -- bitfinex-accounts
//!                                                   # busy wallets on Ethereum and Tron (keys: Ethereum)
//! CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo run -p ct-verify --example error_rates -- court-accounts
//!                                                   # deposit addresses on Ethereum (needs pdftotext)
//! cargo test -p ct-verify --test error_rates                 # then: the rows, the section, the baseline
//! ```
//!
//! Every source document is pinned by its SHA-256 (a changed document stops the run: read it
//! again before using it), every selection rule is a constant here or in ADR-0035, and every
//! population member is either a case or listed with the reason it is not. Labels are off: the
//! engine decides with its heuristics alone.
//!
//! The court part keeps each address's result in the system's temporary folder as it goes
//! (`ct-error-rates-court-<rules>.jsonl`, then `ct-error-rates-court-extra-<rules>.jsonl` for
//! the other documented transfers and the receipt survey): run it again after a stop
//! (blockstream.info limits long runs) and it carries on; delete the files to start afresh.

#[path = "../tests/error_rates/corpus.rs"]
mod corpus;
#[path = "error_rates/court_accounts.rs"]
mod court_accounts;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::time::Duration;

use corpus::*;
use ct_core::{Address, AddressSummary, Chain, OutputSpend, UtxoTx};
use ct_providers::{BitcoinProvider, Esplora};
use ct_trace::testing::{Recorder, Recording, Replay};
use ct_trace::{NoLabels, Seed, trace_bitcoin};
use serde::{Deserialize, Serialize};

/// Cases drawn from the Wasabi 1.x rounds (ADR-0035 B.2).
const WASABI_SAMPLE: usize = 400;
/// Receipts looked at, oldest first, to find the one a court-documented address's trace
/// starts from.
const RECEIPTS_LOOKED_AT: usize = 40;
/// Attempts at reading an address's counts the same from both hosts (busy wallets move).
const COUNT_ATTEMPTS: usize = 4;

/// A file the population is read from, pinned by its SHA-256.
struct Pin {
    id: &'static str,
    url: &'static str,
    sha256: &'static str,
    dated: &'static str,
}

const RAW: &str = "https://raw.githubusercontent.com";

/// Wasabi's source (MIT): the coordinator's fee address in `Constants.cs`
/// (`GetCoordinatorAddress`), and the round code (`CcjRound.cs`, later `CoordinatorRound.cs`),
/// where the coordinator pays itself, with the line each file is relied on for. The first and
/// last release read that name each address, the round code of each era, and the first and
/// last 1.x releases read that name an extended public key instead, with their round code.
const WASABI_FILES: &[(Pin, &str)] = &[
    (
        Pin {
            id: "wasabi-v0.7.0-constants",
            url: "zkSNACKs/WalletWasabi/3fe805f54f41758ab75894c1528d9dff1ef486c6/WalletWasabi/Helpers/Constants.cs",
            sha256: "d65bd5cd06b6935c802667585551f8c6556b148bfb6f232240809d83f68b03ee",
            dated: "2018-07-09",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew\"",
    ),
    (
        Pin {
            id: "wasabi-v0.7.0-ccjround",
            url: "zkSNACKs/WalletWasabi/3fe805f54f41758ab75894c1528d9dff1ef486c6/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs",
            sha256: "430592dcad7566b07c5c0059b564b5e95e6de5d3d6016ce5088620816df5bd51",
            dated: "2018-07-09",
        },
        "transaction.AddOutput(coordinatorFee, coordinatorAddress);",
    ),
    (
        Pin {
            id: "wasabi-v1.0-constants",
            url: "zkSNACKs/WalletWasabi/3a71200c7de850d7ba9ce0ead8b3e9ee4617a540/WalletWasabi/Helpers/Constants.cs",
            sha256: "5d5fe707cb24ad13573875e03ff55dd6b604d190724461adcc411640c6553594",
            dated: "2018-10-31",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew\"",
    ),
    (
        Pin {
            id: "wasabi-v1.0-ccjround",
            url: "zkSNACKs/WalletWasabi/3a71200c7de850d7ba9ce0ead8b3e9ee4617a540/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs",
            sha256: "aa7b5b5f09b3b47e7704cb275d7aa73ba86c46203ffae134d945722c2046da71",
            dated: "2018-10-31",
        },
        "transaction.Outputs.Add(coordinatorFee, coordinatorAddress);",
    ),
    (
        Pin {
            id: "wasabi-v1.1.6-constants",
            url: "zkSNACKs/WalletWasabi/664ca730f39a96d6ef1058178d3cf056aeb73cd0/WalletWasabi/Helpers/Constants.cs",
            sha256: "a9d1847e530204acfd2e276f3205c9ec7b4e2ae849024b7a8af4e051d314e766",
            dated: "2019-07-07",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew\"",
    ),
    (
        Pin {
            id: "wasabi-v1.1.6-ccjround",
            url: "zkSNACKs/WalletWasabi/664ca730f39a96d6ef1058178d3cf056aeb73cd0/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs",
            sha256: "8381de214ad875bc0de51e5c95cdb6216ad12cecad9b5aa14a22a5a5926a72ab",
            dated: "2019-07-07",
        },
        "transaction.Outputs.AddWithOptimize(coordinatorFee, coordinatorAddress);",
    ),
    (
        Pin {
            id: "wasabi-v1.1.7-constants",
            url: "zkSNACKs/WalletWasabi/073e381bb3212269baec1396381c8e094f8bc131/WalletWasabi/Helpers/Constants.cs",
            sha256: "57835fd9c11879a85937cd939f2aad0055c276433592942509a2ce7ddf4611a2",
            dated: "2019-09-11",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw\"",
    ),
    (
        Pin {
            id: "wasabi-v1.1.9-ccjround",
            url: "zkSNACKs/WalletWasabi/d0b62b08c3b55bf4ae8adfea302d0861da3cbe49/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs",
            sha256: "1878b0e014820d5ffb137289edb9e0369b6dd4010317653b362e3bf00f1de584",
            dated: "2019-09-13",
        },
        "transaction.Outputs.AddWithOptimize(coordinatorFee, coordinatorAddress);",
    ),
    (
        Pin {
            id: "wasabi-v1.1.10.3-constants",
            url: "zkSNACKs/WalletWasabi/d018d8278356a57049c9114ed61c82bc9ebb7268/WalletWasabi/Helpers/Constants.cs",
            sha256: "e002d866df6a70f4fd1af8ca9e1b171a2ed83e6498144a1591278f5aacfc1870",
            dated: "2020-03-03",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw\"",
    ),
    (
        Pin {
            id: "wasabi-v1.1.11-constants",
            url: "zkSNACKs/WalletWasabi/c4e330245bc1cfada1f9a68ea53ead2bda175362/WalletWasabi/Helpers/Constants.cs",
            sha256: "56f29f8967d0943c3bcb2ca800f1f4f13d69e21f9c9a9dac7ada8af51ea17802",
            dated: "2020-04-05",
        },
        "FallBackCoordinatorExtPubKey",
    ),
    (
        Pin {
            id: "wasabi-v1.1.11-coordinatorround",
            url: "zkSNACKs/WalletWasabi/c4e330245bc1cfada1f9a68ea53ead2bda175362/WalletWasabi/CoinJoin/Coordinator/Rounds/CoordinatorRound.cs",
            sha256: "6b63b32d344b9fbe0ed8569854abdd7c53749ed40c5f7ad75098350052588375",
            dated: "2020-04-05",
        },
        "var coordinatorScript = RoundConfig.GetNextCleanCoordinatorScript();",
    ),
    (
        Pin {
            id: "wasabi-v1.1.13.1-constants",
            url: "zkSNACKs/WalletWasabi/22704fff005f1f7336fb9249e24393f614352f1d/WalletWasabi/Helpers/Constants.cs",
            sha256: "cd4556a2c76273f6e60d94641b3f9935ac5ea820d2fa9d750868752b77b089e1",
            dated: "2022-03-21",
        },
        "FallBackCoordinatorExtPubKey",
    ),
    (
        Pin {
            id: "wasabi-v1.1.13.1-coordinatorround",
            url: "zkSNACKs/WalletWasabi/22704fff005f1f7336fb9249e24393f614352f1d/WalletWasabi/CoinJoin/Coordinator/Rounds/CoordinatorRound.cs",
            sha256: "353bf10009d27b0f476192fc2f96cd1a69ffb5a12eaea7afcc086cc6a23f8433",
            dated: "2022-03-21",
        },
        "RoundConfig.DeriveCoordinatorScript(derivationIndex)",
    ),
];

/// Files that must not name a coordinator address (the releases that use an extended public
/// key instead).
const WITHOUT_ADDRESS: [&str; 2] = ["wasabi-v1.1.11-constants", "wasabi-v1.1.13.1-constants"];

const FEE_ADDRESSES: [(&str, &str, &str); 2] = [
    (
        "bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew",
        "wasabi-v0.7.0-constants",
        "v0.7.0 (2018-07-09) to v1.1.6 (2019-07-07)",
    ),
    (
        "bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw",
        "wasabi-v1.1.7-constants",
        "v1.1.7 (2019-09-11) to v1.1.10.3 (2020-03-03)",
    ),
];

/// The forfeiture complaints (US government works), with the number of Defendant Properties
/// their Attachment A lists.
const DOCUMENTS: [(Pin, u32); 2] = [
    (
        Pin {
            id: "1:20-cv-00606",
            url: "https://www.justice.gov/opa/press-release/file/1253491/download",
            sha256: "1a6b6c8e2da546a5a5bb20d3d1510517bc8c9d7be39c6f6e0ac74b0734da96fc",
            dated: "2020-03-02",
        },
        113,
    ),
    (
        Pin {
            id: "1:20-cv-02396",
            url: "https://www.justice.gov/opa/press-release/file/1310421/dl",
            sha256: "ae493b3bf4181e24ed14a19278046f18f5fd14dd9e801d8cf9679d414427a906",
            dated: "2020-08-27",
        },
        280,
    ),
];

/// What a document says a range of its Defendant Properties are.
struct Said {
    doc: &'static str,
    first: u32,
    last: u32,
    /// `account`, `own` or `connected` (see `corpus::Property::class`).
    class: &'static str,
    /// For `account`: the exchange, as the document names it.
    entity: &'static str,
    /// Where the document says so, and its words.
    words: &'static str,
    /// Why the range is left out without reading the chain ("" when it is traced).
    left_out: &'static str,
}

/// Why addresses the complaints only connect to the laundering are left out.
const CONNECTED: &str = "the complaint connects it to the laundering but does not say whose it \
     is (no words of ownership or control): no truth for whether a trace should stop there";

/// What each document says its Defendant Properties are. Read by hand from the complaints
/// (2026-12-10); every Bitcoin address in Attachment A must fall in a range here, or the run
/// stops. `own` only where the complaint uses words of ownership or control.
const SAID: &[Said] = &[
    Said {
        doc: "1:20-cv-00606",
        first: 1,
        last: 34,
        class: "own",
        entity: "",
        words: "¶88: \"approximately 18 different clusters, comprised of approximately 200 different BTC addresses (including Defendant Properties 1 through 34 and Defendant Property 91), that received 383.79970162 BTC ... To further connect these clusters and illustrate the common ownership, the diagram shows how accounts at various exchanges withdrew to multiple clusters listed and some of the clusters exchanged BTC amongst themselves.\"; ¶89: \"From these 18 clusters, the subjects began to layer with peel chains and mix the BTC\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 35,
        last: 43,
        class: "connected",
        entity: "",
        words: "¶46: \"Within the many peel chains, multiple BTC address (Defendant Properties 35-43) maintained a balance of BTC traceable to the theft.\"",
        left_out: CONNECTED,
    },
    Said {
        doc: "1:20-cv-00606",
        first: 44,
        last: 49,
        class: "account",
        entity: "VCE10",
        words: "¶89: \"Some of the accounts that received the stolen ETH still maintain a balance of stolen virtual currency and are held at various virtual currency exchanges, including ... VCE10 (Defendant Properties 44-49)\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 50,
        last: 52,
        class: "account",
        entity: "VCE3",
        words: "¶40: \"The account at VCE3 receiving the 264.454103 BTC ($1,818,972.13) (which included Defendant Properties 50 through 52) also involved altered KYC photos.\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 53,
        last: 54,
        class: "account",
        entity: "VCE12",
        words: "¶89: \"... and VCE12 (Defendant Properties 53 and 54)\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 55,
        last: 62,
        class: "account",
        entity: "VCE6",
        words: "¶44: \"Accounts at VCE5 (Defendant Properties 65-70) and VCE6 (Defendant Properties 55-62) received the bulk of the laundered funds from the hack of The Exchange 1.\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 63,
        last: 64,
        class: "account",
        entity: "VCE1",
        words: "¶39: \"Another account at VCE1 (Defendant Property 63)\"; ¶35: \"one account at VCE1 (Defendant Property 64)\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 65,
        last: 70,
        class: "account",
        entity: "VCE5",
        words: "¶44: \"Accounts at VCE5 (Defendant Properties 65-70) and VCE6 (Defendant Properties 55-62) received the bulk of the laundered funds from the hack of The Exchange 1.\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 71,
        last: 80,
        class: "account",
        entity: "VCE8",
        words: "¶71: \"Li Jiadong's advertisement on another virtual currency exchange (\"VCE8\") ... Li Jiadong maintained multiple addresses on VCE8, consisting of Defendant Properties 71 through 80.\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 81,
        last: 81,
        class: "connected",
        entity: "",
        words: "¶33: \"they transferred all 11,000 LTC to LLzTJFu3UcwXRrwaq2gLKnJaWWt3oGHVMK (Defendant Property 81)\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 82,
        last: 82,
        class: "account",
        entity: "another exchange (¶83)",
        words: "¶83: \"into an account at another exchange (Defendant Property 82)\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 83,
        last: 84,
        class: "account",
        entity: "VCE7",
        words: "¶66: \"Tian Yinyin also had an account at VCE7 (Defendant Property 83, which included the deposit address identified as Defendant Property 84), a U.S.-based exchange\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 85,
        last: 90,
        class: "account",
        entity: "VCE11",
        words: "¶89: \"... VCE11 (Defendant Properties 85-90)\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 91,
        last: 91,
        class: "own",
        entity: "",
        words: "¶88: \"approximately 18 different clusters, comprised of approximately 200 different BTC addresses (including Defendant Properties 1 through 34 and Defendant Property 91), that received 383.79970162 BTC ... To further connect these clusters and illustrate the common ownership, the diagram shows how accounts at various exchanges withdrew to multiple clusters listed and some of the clusters exchanged BTC amongst themselves.\"; ¶89: \"From these 18 clusters, the subjects began to layer with peel chains and mix the BTC\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 92,
        last: 97,
        class: "account",
        entity: "VCE4",
        words: "¶89: \"... VCE 4 (Defendant Properties 92-97)\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 98,
        last: 111,
        class: "account",
        entity: "VCE4",
        words: "¶36: \"The account at VCE4 into which the funds were laundered controlled the addresses listed as Defendant Properties 98 through 111.\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 112,
        last: 112,
        class: "account",
        entity: "VCE2",
        words: "¶41: \"An account at VCE2 (Defendant Property 112) received approximately 406.095468 BTC ($3,408,849.46). This account at VCE2 was linked to the account at VCE4 (which included Defendant Properties 98 through 111) that received BTC from The Exchange 1\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-00606",
        first: 113,
        last: 113,
        class: "account",
        entity: "VCE9",
        words: "¶85: \"approximately 5 ETH was deposited into an account at another virtual currency exchange (\"VCE9\") (Defendant Property 113)\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 1,
        last: 1,
        class: "account",
        entity: "Exchange 9",
        words: "¶24: \"The funds associated with transaction ID 6918d31f (\"Defendant Property 1\") are currently frozen at Exchange 9\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 2,
        last: 3,
        class: "account",
        entity: "Exchange 4",
        words: "¶28-29: addresses starting with 0x52cb (\"Defendant Property 2\") and 0xeda8 (\"Defendant Property 3\"); \"Defendant Property 1 and Defendant Property 2 were hosted at a virtual currency exchange (\"Exchange 4\")\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 4,
        last: 4,
        class: "account",
        entity: "Exchange 4",
        words: "¶34: \"At approximately 10:29 and 18:10, Target Actor 1 received Deposit Numbers 2 and 7 (in the chart of deposits above) in another address (\"Defendant Property 4\") held within Target Actor 1's account at Exchange 4. These two deposits were in a different cryptocurrency, Tether (\"USDT\").\"",
        left_out: "the deposits the complaint describes were Tether (¶34: \"These two deposits were in a \
             different cryptocurrency, Tether (\"USDT\").\"; ¶36: Deposit Number 4 \"in the form of \
             USDT\"), which at a Bitcoin address moves on the Omni Layer; the bitcoin the address \
             ever received, 40,126 sats in 5 outputs (both hosts, 2026-12-10), are small payments \
             such as fee top-ups, not a deposit the complaint describes",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 5,
        last: 5,
        class: "connected",
        entity: "",
        words: "¶35: \"traced to an intermediary address starting with 0x1016 (\"Defendant Property 5\")\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 6,
        last: 6,
        class: "account",
        entity: "Exchange 6",
        words: "¶35: \"deposited to an account (\"Defendant Property 6\") at a virtual currency exchange (\"Exchange 6\")\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 8,
        last: 22,
        class: "own",
        entity: "",
        words: "¶43: \"Target Actor 1 sent the BTC successfully withdrawn from his Exchange 4 account to a cluster including the bitcoin address beginning with 1BHnp (\"Defendant Property 8\") and approximately 14 additional BTC addresses (\"Defendant Property 9\" through \"Defendant Property 22\").\"; ¶44: \"Other BTC addresses and clusters associated with cluster 1BHnp sent to address Defendant Property 23 as well, further illustrating common ownership as the funds regroup at the same destination after being layered.\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 23,
        last: 23,
        class: "own",
        entity: "",
        words: "¶44: \"BTC from cluster 1BHnp, containing Defendant Property 8 through Defendant Property 22, was sent primarily to three intermediary BTC clusters and then to a BTC address starting with 1DXbM (\"Defendant Property 23\"). Other BTC addresses and clusters associated with cluster 1BHnp sent to address Defendant Property 23 as well, further illustrating common ownership as the funds regroup at the same destination after being layered.\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 24,
        last: 24,
        class: "connected",
        entity: "",
        words: "¶47: \"converted to 0.15012721 BTC and sent to a BTC address starting with bc1qxsafg (\"Defendant Property 24\"). Defendant Property 24 has transacted with cluster 1BHnp, containing Defendant Property 8 through Defendant Property 22.\"",
        left_out: CONNECTED,
    },
    Said {
        doc: "1:20-cv-02396",
        first: 25,
        last: 130,
        class: "account",
        entity: "Exchange 11",
        words: "¶51: \"sent the tokens to approximately 106 different accounts (\"Defendant Property 25\" through \"Defendant Property 130\") held at another exchange (\"Exchange 11\")\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 131,
        last: 163,
        class: "connected",
        entity: "",
        words: "¶54: \"approximately 208.1268 BTC were withdrawn to four BTC clusters, which contained addresses enumerated as \"Defendant Property 131\" through \"Defendant Property 163.\"\"",
        left_out: CONNECTED,
    },
    Said {
        doc: "1:20-cv-02396",
        first: 164,
        last: 165,
        class: "account",
        entity: "Exchange 11",
        words: "¶55: \"Exchange 10 - Partner 2 owned two accounts (\"Defendant Property 164\" and \"Defendant Property 165\") at Exchange 11.\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 166,
        last: 168,
        class: "connected",
        entity: "",
        words: "¶56: \"these two accounts sent approximately 1.9995 BTC to a BTC cluster starting with bc1qkr8m4 (containing addresses enumerated as \"Defendant Property 166\" through \"Defendant Property 168\")\"; ¶57: \"Cluster bc1qkr8m4 sent BTC to one of the four previously mentioned BTC clusters\"",
        left_out: CONNECTED,
    },
    Said {
        doc: "1:20-cv-02396",
        first: 169,
        last: 169,
        class: "account",
        entity: "Exchange 11",
        words: "¶58: \"sent the stolen 144,363.89 USDT to another account (\"Defendant Property 169\") at Exchange 11\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 170,
        last: 171,
        class: "connected",
        entity: "",
        words: "¶59: \"were both sent to the same address starting with 0x8bB (\"Defendant Property 170\"). Then the stolen USDT and ETH was sent to an address starting with 0x742 (\"Defendant Property 171\").\"",
        left_out: "",
    },
    Said {
        doc: "1:20-cv-02396",
        first: 172,
        last: 280,
        class: "connected",
        entity: "",
        words: "¶61: \"These four clusters are connected via cluster 1LEvp (containing \"Defendant Property 172\" through \"Defendant Property 280\") to cluster 1BHnp\"",
        left_out: CONNECTED,
    },
];

/// A transfer into an address that a complaint documents with its time and amount: the
/// first such transfer for each address. It is the receipt paying exactly that amount in a
/// block from the stated minute to `DOCUMENTED_MINUTES` later (UTC), and it must be the only
/// one.
struct Documented {
    doc: &'static str,
    dp: u32,
    /// UTC date and minute, as `YYYY-MM-DD HH:MM`.
    at: &'static str,
    sats: u64,
    /// How many transfers into the address the complaint documents.
    of: usize,
    words: &'static str,
}

const DOCUMENTED: &[Documented] = &[
    Documented {
        doc: "1:20-cv-00606",
        dp: 57,
        at: "2018-07-14 00:59",
        sats: 3_000_000_000,
        of: 1,
        words: "¶44, July 14, 2018: \"At 12:59 am, the subjects peeled off 30 BTC from Address F and laundered it to an account at VCE6 (Defendant Property 57).\"",
    },
    Documented {
        doc: "1:20-cv-00606",
        dp: 58,
        at: "2018-07-16 03:29",
        sats: 3_500_000_000,
        of: 1,
        words: "¶44, July 16, 2018: \"At 3:29 am, the subjects peeled off 35 BTC from Address F and laundered it to an account at VCE6 (Defendant Property 58).\"",
    },
    Documented {
        doc: "1:20-cv-00606",
        dp: 59,
        at: "2018-07-12 01:00",
        sats: 2_000_000_000,
        of: 2,
        words: "¶44, July 12, 2018: \"At 1:00 am, the subjects laundered 20 BTC from Addresses A to an account at VCE6 (Defendant Property 59).\"",
    },
    Documented {
        doc: "1:20-cv-00606",
        dp: 65,
        at: "2018-07-14 01:40",
        sats: 2_500_000_000,
        of: 1,
        words: "¶44, July 14, 2018: \"At 1:40 am, the subjects peeled off 25 BTC from Address I and laundered it to an account at VCE5 (Defendant Property 65).\"",
    },
    Documented {
        doc: "1:20-cv-00606",
        dp: 68,
        at: "2018-07-12 01:00",
        sats: 3_000_000_000,
        of: 6,
        words: "¶44, July 12, 2018: \"At 1:00 am, the subjects laundered 30 BTC from Addresses A to an account at VCE5 (Defendant Property 68).\"",
    },
];

/// How many minutes after the time a complaint states a documented transfer's block may be.
/// The times are not always the block's: a transaction is in a block some minutes after it was
/// sent (1:20-cv-00606 ¶44's "2:12 am" 20 BTC to DP68 on 15 July 2018 is in a block of 02:25,
/// its 80-address transfer "at 3:35 am" in one of 03:45).
const DOCUMENTED_MINUTES: u64 = 30;

/// The other transfers a complaint documents into a case's address: traced as the case is,
/// from that transfer, and reported beside it (not counted: a case is an address). `dp` is the
/// property whose address the chain shows it paid.
struct OtherTransfer {
    doc: &'static str,
    dp: u32,
    at: &'static str,
    sats: u64,
    /// Which of the documented transfers it is.
    which: &'static str,
    words: &'static str,
}

const OTHER_DOCUMENTED: &[OtherTransfer] = &[
    OtherTransfer {
        doc: "1:20-cv-00606",
        dp: 59,
        at: "2018-07-12 02:02",
        sats: 3_000_000_000,
        which: "the 2nd of 2 documented into DP59",
        words: "¶44, July 12, 2018: \"At 2:02 am, the subjects peeled off 30 BTC from Address C and laundered it to an account at VCE6 (Defendant Property 59).\"",
    },
    OtherTransfer {
        doc: "1:20-cv-00606",
        dp: 68,
        at: "2018-07-12 02:02",
        sats: 2_000_000_000,
        which: "the 2nd of 6 documented into DP68",
        words: "¶44, July 12, 2018: \"At 2:02 am, the subjects peeled off 20 BTC from Address B and laundered it to an account at VCE5 (Defendant Property 68).\"",
    },
    OtherTransfer {
        doc: "1:20-cv-00606",
        dp: 68,
        at: "2018-07-14 00:59",
        sats: 1_000_000_000,
        which: "the 3rd of 6 documented into DP68",
        words: "¶44, July 14, 2018: \"At 12:59 am, the subjects peeled off 10 BTC from Address H and laundered it to an account at VCE5 (Defendant Property 68).\"",
    },
    OtherTransfer {
        doc: "1:20-cv-00606",
        dp: 68,
        at: "2018-07-14 02:21",
        sats: 3_900_000_000,
        which: "the 4th of 6 documented into DP68",
        words: "¶44, July 14, 2018: \"At 2:21 am, the subjects peeled off 39 BTC from Address J and laundered it to an account at VCE5 (Defendant Property 68).\"",
    },
    OtherTransfer {
        doc: "1:20-cv-00606",
        dp: 68,
        at: "2018-07-15 02:12",
        sats: 3_000_000_000,
        which: "the 5th of 6 documented into DP68",
        words: "¶44, July 15, 2018: \"At 2:12 am, the subjects peeled off 30 BTC from Address K and laundered it to an account at VCE5 (Defendant Property 68).\"",
    },
    OtherTransfer {
        doc: "1:20-cv-00606",
        dp: 68,
        at: "2018-07-15 02:12",
        sats: 2_000_000_000,
        which: "the 6th of 6 documented into DP68",
        words: "¶44, July 15, 2018: \"At 2:12 am, the subjects peeled off 20 BTC from Address L and laundered it to an account at VCE5 (Defendant Property 68).\"",
    },
    OtherTransfer {
        doc: "1:20-cv-00606",
        dp: 68,
        at: "2018-07-14 01:40",
        sats: 2_500_000_000,
        which: "the one documented into DP65 (also at VCE5), which the chain shows paid to DP68's address",
        words: "¶44, July 14, 2018: \"At 1:40 am, the subjects peeled off 25 BTC from Address I and laundered it to an account at VCE5 (Defendant Property 65).\"",
    },
];

/// Whether a block time is in the stated minute or up to `DOCUMENTED_MINUTES` after it.
fn at_or_after(time: u64, at: &str) -> bool {
    (0..=DOCUMENTED_MINUTES)
        .any(|k| time >= k * 60 && ct_core::time::format_utc(time - k * 60).starts_with(at))
}

/// Bitfinex's own list of its wallets, at the repository's latest commit.
const BITFINEX: Pin = Pin {
    id: "bitfinex-wallets",
    url: "https://raw.githubusercontent.com/bitfinexcom/pub/83d06bdb5f5a2ce05d5ba2db5a426dd44c9f5128/wallets.txt",
    sha256: "1ffb55547342927abf5a6bc5486b8842342f90e9b598489cdf65199fbaa55a55",
    dated: "2022-12-12",
};

#[tokio::main]
async fn main() {
    let what: Vec<String> = std::env::args().skip(1).collect();
    if what.is_empty() {
        eprintln!(
            "usage: error_rates <wasabi|wasabi-sources|court|bitfinex|bitfinex-accounts|court-accounts|all>..."
        );
        std::process::exit(2);
    }
    let b = Builder::new();
    for w in &what {
        let r = match w.as_str() {
            "wasabi" => b.wasabi().await,
            "wasabi-sources" => b.wasabi_sources_only().await,
            "court" => b.court().await,
            "bitfinex" => b.bitfinex().await,
            "bitfinex-accounts" => b.bitfinex_accounts().await,
            "court-accounts" => b.court_accounts().await,
            "all" => {
                let r = b.bitfinex().await;
                let r = match r {
                    Ok(()) => b.court().await,
                    e => e,
                };
                match r {
                    Ok(()) => b.wasabi().await,
                    e => e,
                }
            }
            other => Err(format!("unknown part {other}")),
        };
        if let Err(e) = r {
            eprintln!("stopped: {e}");
            std::process::exit(1);
        }
    }
}

struct Builder {
    web: reqwest::Client,
    mp: Esplora,
    bs: Esplora,
    /// Confirmed transactions both hosts gave the same (they do not change): read once.
    agreed: std::sync::Mutex<BTreeMap<String, UtxoTx>>,
    /// Spends both hosts gave the same, once every output is spent and confirmed.
    spent: std::sync::Mutex<BTreeMap<String, Vec<OutputSpend>>>,
    /// Counts both hosts gave the same, and when: a count read in the last minutes is used
    /// again when it equals what a trace read (else both hosts are read again).
    counts: std::sync::Mutex<BTreeMap<String, (std::time::Instant, AddressSummary)>>,
}

/// How long agreed counts are reused for checking a trace's reading.
const COUNTS_REUSED: Duration = Duration::from_secs(15 * 60);

/// One entry of mempool.space's address history summary (newest first).
#[derive(Debug, Clone, Deserialize)]
struct SummaryEntry {
    txid: String,
    /// Absent or 0 while unconfirmed.
    #[serde(default)]
    height: Option<u64>,
    /// Block time (Unix seconds); absent while unconfirmed.
    #[serde(default)]
    time: Option<u64>,
    value: i64,
}

fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    ct_core::time::format_utc(now)[..10].to_string()
}

fn btc(a: &str) -> Result<Address, String> {
    Address::parse(Chain::Bitcoin, a).map_err(|e| format!("{a}: {e}"))
}

/// The counts the busy-wallet rule and the verifier use (confirmed only).
fn confirmed(s: &AddressSummary) -> (u64, u64, u128, u64, u128) {
    (
        s.tx_count,
        s.received_outputs,
        s.received,
        s.spent_outputs,
        s.spent,
    )
}

fn pays(tx: &UtxoTx, a: &str) -> bool {
    tx.outputs
        .iter()
        .any(|o| o.address.as_ref().is_some_and(|x| x.as_str() == a))
}

fn spends(tx: &UtxoTx, a: &str) -> bool {
    tx.inputs
        .iter()
        .any(|i| i.address.as_ref().is_some_and(|x| x.as_str() == a))
}

impl Builder {
    fn new() -> Self {
        // Slower than the app towards blockstream.info, from which every fact is read once
        // more here, and patient with rate limits.
        let mut config = ct_providers::public_http_config();
        config
            .host_intervals
            .insert("blockstream.info".into(), Duration::from_millis(800));
        config.max_rate_limit_retries = 10;
        let http = ct_providers::HttpClient::new(config).expect("an HTTP client");
        Builder {
            web: reqwest::Client::builder()
                .timeout(Duration::from_secs(180))
                .user_agent("chaintrail-error-rates")
                .build()
                .unwrap(),
            mp: Esplora::mempool_space(http.clone()),
            bs: Esplora::blockstream(http),
            agreed: Default::default(),
            spent: Default::default(),
            counts: Default::default(),
        }
    }

    async fn bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut last = String::new();
        for attempt in 0..4 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(5 * attempt)).await;
            }
            match self.web.get(url).send().await {
                Ok(r) if r.status().is_success() => {
                    return r
                        .bytes()
                        .await
                        .map(|b| b.to_vec())
                        .map_err(|e| format!("{url}: {e}"));
                }
                Ok(r) => last = format!("{url}: HTTP {}", r.status()),
                Err(e) => last = format!("{url}: {e}"),
            }
        }
        Err(last)
    }

    /// A pinned file, refused if it is not the one read when the corpus was designed.
    async fn pinned(&self, url: &str, sha256: &str) -> Result<Vec<u8>, String> {
        let b = self.bytes(url).await?;
        let got = sha256_hex(&b);
        if got != sha256 {
            return Err(format!(
                "{url} changed (SHA-256 {got}, pinned {sha256}): read it again before using it"
            ));
        }
        Ok(b)
    }

    /// The same transaction from both hosts, or why not.
    async fn agreed_tx(&self, txid: &str) -> Result<Result<UtxoTx, String>, String> {
        if let Some(t) = self.agreed.lock().unwrap().get(txid) {
            return Ok(Ok(t.clone()));
        }
        let (a, b) = tokio::join!(retry(|| self.mp.tx(txid)), retry(|| self.bs.tx(txid)));
        let (a, b) = (a?, b?);
        if a == b {
            if a.block.is_some() {
                self.agreed
                    .lock()
                    .unwrap()
                    .insert(txid.to_string(), a.clone());
            }
            Ok(Ok(a))
        } else {
            Ok(Err(format!(
                "transaction {txid}: mempool.space and blockstream.info differ"
            )))
        }
    }

    async fn agreed_outspends(
        &self,
        txid: &str,
    ) -> Result<Result<Vec<OutputSpend>, String>, String> {
        if let Some(s) = self.spent.lock().unwrap().get(txid) {
            return Ok(Ok(s.clone()));
        }
        let (a, b) = tokio::join!(
            retry(|| self.mp.outspends(txid)),
            retry(|| self.bs.outspends(txid))
        );
        let (a, b) = (a?, b?);
        Ok(if a == b {
            if a.iter().all(|s| s.spent && s.block.is_some()) {
                self.spent
                    .lock()
                    .unwrap()
                    .insert(txid.to_string(), a.clone());
            }
            Ok(a)
        } else {
            Err(format!(
                "spends of {txid}: mempool.space and blockstream.info differ"
            ))
        })
    }

    /// An address's counts as both hosts give them (confirmed counts equal), read again a few
    /// times while a busy address moves.
    async fn agreed_summary(&self, a: &Address) -> Result<Result<AddressSummary, String>, String> {
        let mut last = String::new();
        for attempt in 0..COUNT_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(20)).await;
            }
            let (x, y) = tokio::join!(
                retry(|| self.mp.address_summary(a)),
                retry(|| self.bs.address_summary(a))
            );
            let (x, y) = (x?, y?);
            if confirmed(&x) == confirmed(&y) {
                self.counts.lock().unwrap().insert(
                    a.as_str().to_string(),
                    (std::time::Instant::now(), x.clone()),
                );
                return Ok(Ok(x));
            }
            last = format!(
                "counts of {a}: mempool.space {:?}, blockstream.info {:?}",
                confirmed(&x),
                confirmed(&y)
            );
        }
        Ok(Err(last))
    }

    /// Every transaction in an address's history, oldest first, with its net value to the
    /// address: mempool.space's history summary (newest 5,000), then its paged history for
    /// older ones; the count must be the one both hosts give.
    async fn history(
        &self,
        a: &Address,
        tx_count: u64,
    ) -> Result<Vec<(SummaryEntry, Option<UtxoTx>)>, String> {
        let url = format!("https://mempool.space/api/address/{a}/txs/summary");
        let list: Vec<SummaryEntry> =
            serde_json::from_slice(&self.bytes(&url).await?).map_err(|e| format!("{url}: {e}"))?;
        // Confirmed only, as the counts are.
        let list: Vec<SummaryEntry> = list
            .into_iter()
            .filter(|e| e.height.unwrap_or(0) > 0)
            .collect();
        let mut seen: BTreeSet<String> = list.iter().map(|e| e.txid.clone()).collect();
        let mut out: Vec<(SummaryEntry, Option<UtxoTx>)> =
            list.into_iter().map(|e| (e, None)).collect();
        while (out.len() as u64) < tx_count {
            let last = out.last().map(|(e, _)| e.txid.clone());
            let page = retry(|| self.mp.address_txs(a, last.as_deref())).await?;
            if page.is_empty() {
                break;
            }
            let mut new = 0;
            for t in page {
                if !seen.insert(t.txid.clone()) {
                    continue;
                }
                new += 1;
                let inn: i64 = t
                    .inputs
                    .iter()
                    .filter(|i| i.address.as_ref() == Some(a))
                    .map(|i| i.value as i64)
                    .sum();
                let outv: i64 = t
                    .outputs
                    .iter()
                    .filter(|o| o.address.as_ref() == Some(a))
                    .map(|o| o.value as i64)
                    .sum();
                let height = t.block.as_ref().map(|b| b.height);
                let time = t.block.as_ref().map(|b| b.time);
                out.push((
                    SummaryEntry {
                        txid: t.txid.clone(),
                        height,
                        time,
                        value: outv - inn,
                    },
                    Some(t),
                ));
            }
            if new == 0 {
                break;
            }
            eprintln!("  {a}: {} of {tx_count} transactions listed", out.len());
        }
        if out.len() as u64 != tx_count {
            return Err(format!(
                "{a}: {} transactions listed, both hosts count {tx_count}",
                out.len()
            ));
        }
        out.reverse();
        Ok(out)
    }

    // ---- CoinJoin detection: Wasabi 1.x rounds ----

    /// Every pinned Wasabi file, read and checked: its SHA-256, the line it is relied on for,
    /// and no coordinator address where the release uses an extended key instead.
    async fn wasabi_sources(&self) -> Result<Vec<SourceFile>, String> {
        let mut sources = Vec::new();
        for (pin, needle) in WASABI_FILES {
            let url = format!("{RAW}/{}", pin.url);
            let b = self.pinned(&url, pin.sha256).await?;
            let text = String::from_utf8_lossy(&b);
            if !text.contains(needle) {
                return Err(format!("{url} does not contain {needle}"));
            }
            if WITHOUT_ADDRESS.contains(&pin.id) && text.contains("MainNetCoordinatorAddress") {
                return Err(format!("{url} names a coordinator address"));
            }
            sources.push(SourceFile {
                id: pin.id.into(),
                url,
                sha256: pin.sha256.into(),
                dated: pin.dated.into(),
            });
        }
        Ok(sources)
    }

    fn fee_addresses() -> Vec<FeeAddress> {
        FEE_ADDRESSES
            .iter()
            .map(|(a, s, r)| FeeAddress {
                address: a.to_string(),
                source: s.to_string(),
                releases: r.to_string(),
            })
            .collect()
    }

    /// The Wasabi corpus's sources read and checked again, and written with the committed
    /// chain data unchanged (no chain request): for a source added after the chain was read.
    async fn wasabi_sources_only(&self) -> Result<(), String> {
        let mut corpus: WasabiCorpus = read_gz(WASABI)?;
        corpus.sources = self.wasabi_sources().await?;
        corpus.fee_addresses = Self::fee_addresses();
        let sha = write_gz(WASABI, &corpus);
        eprintln!(
            "wasabi: {} source files checked and written; chain data as read {}; {WASABI} {sha}",
            corpus.sources.len(),
            corpus.read
        );
        Ok(())
    }

    async fn wasabi(&self) -> Result<(), String> {
        let sources = self.wasabi_sources().await?;
        let mut population = Vec::new();
        for (address, _, _) in FEE_ADDRESSES {
            let a = btc(address)?;
            let s = self.agreed_summary(&a).await??;
            eprintln!("{address}: {} transactions", s.tx_count);
            let hist = self.history(&a, s.tx_count).await?;
            let net: i128 = hist.iter().map(|(e, _)| e.value as i128).sum();
            if net != s.received as i128 - s.spent as i128 {
                return Err(format!(
                    "{address}: the history adds up to {net} sats, both hosts say {}",
                    s.received as i128 - s.spent as i128
                ));
            }
            for (e, tx) in hist {
                let pays_it = if e.value > 0 {
                    true
                } else {
                    let tx = match tx {
                        Some(t) => t,
                        None => retry(|| self.mp.tx(&e.txid)).await?,
                    };
                    pays(&tx, address)
                };
                population.push(HistoryTx {
                    txid: e.txid,
                    height: e.height.unwrap_or(0),
                    address: address.to_string(),
                    pays: pays_it,
                });
            }
        }
        let mut order: Vec<&HistoryTx> = population.iter().filter(|h| h.pays).collect();
        order.sort_by_key(|h| draw_order("wasabi", &h.txid));
        order.dedup_by_key(|h| h.txid.clone());
        let mut drawn = Vec::new();
        let mut txs = BTreeMap::new();
        for h in order {
            if txs.len() == WASABI_SAMPLE {
                break;
            }
            let reason = match self.agreed_tx(&h.txid).await? {
                Err(e) => Some(format!("data disagreement: {e}")),
                Ok(t) if !pays(&t, &h.address) => {
                    Some("does not pay the fee address (both hosts)".to_string())
                }
                Ok(t) => {
                    let c = compact(&t);
                    if expand(&c) != t {
                        return Err(format!("{}: the compact form loses data", t.txid));
                    }
                    txs.insert(t.txid.clone(), c);
                    None
                }
            };
            if drawn.len() % 25 == 0 {
                eprintln!("  drawn {}, admitted {}", drawn.len(), txs.len());
            }
            drawn.push(Drawn {
                txid: h.txid.clone(),
                excluded: reason,
            });
        }
        let corpus = WasabiCorpus {
            read: today(),
            sources,
            fee_addresses: Self::fee_addresses(),
            population,
            sample_size: WASABI_SAMPLE,
            drawn,
            txs,
        };
        let sha = write_gz(WASABI, &corpus);
        eprintln!(
            "wasabi: {} in the population, {} drawn, {} admitted; {WASABI} {sha}",
            corpus.population.len(),
            corpus.drawn.len(),
            corpus.txs.len()
        );
        Ok(())
    }

    // ---- Service stops at court-documented addresses ----

    async fn court(&self) -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("ct-error-rates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut documents = Vec::new();
        let mut population = Vec::new();
        for (pin, count) in &DOCUMENTS {
            let pdf = self.pinned(pin.url, pin.sha256).await?;
            let path = dir.join(format!("{}.pdf", pin.sha256));
            std::fs::write(&path, &pdf).map_err(|e| e.to_string())?;
            let out = std::process::Command::new("pdftotext")
                .arg("-layout")
                .arg(&path)
                .arg("-")
                .output()
                .map_err(|e| format!("pdftotext (poppler-utils) is needed: {e}"))?;
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            let listed = attachment_a(&text, *count).map_err(|e| format!("{}: {e}", pin.id))?;
            for (dp, entry) in listed {
                let address = Address::parse(Chain::Bitcoin, &entry)
                    .ok()
                    .map(|a| a.as_str().to_string());
                let said = SAID
                    .iter()
                    .find(|s| s.doc == pin.id && (s.first..=s.last).contains(&dp));
                if address.is_some() && said.is_none() {
                    return Err(format!(
                        "{} DP{dp} is a Bitcoin address the table does not describe: read the document",
                        pin.id
                    ));
                }
                population.push(Property {
                    doc: pin.id.into(),
                    dp,
                    listed: entry,
                    address,
                    class: said.map(|s| s.class.to_string()),
                    entity: said
                        .filter(|s| !s.entity.is_empty())
                        .map(|s| s.entity.to_string()),
                    said: said.map(|s| s.words.to_string()),
                });
            }
            documents.push(SourceFile {
                id: pin.id.into(),
                url: pin.url.into(),
                sha256: pin.sha256.into(),
                dated: pin.dated.into(),
            });
        }
        let _ = std::fs::remove_dir_all(&dir);
        // Each property's result is kept as soon as it is known, so a run stopped (a host's
        // rate limit) goes on where it stopped; the file is tied to the documents and rules.
        let progress = progress_path(&documents);
        let mut done: BTreeMap<String, Progress> = BTreeMap::new();
        if let Ok(text) = std::fs::read_to_string(&progress) {
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                let d: Progress = serde_json::from_str(line).map_err(|e| e.to_string())?;
                done.insert(d.key.clone(), d);
            }
            eprintln!("{}: {} properties done", progress.display(), done.len());
        }
        for p in &population {
            let Some(address) = &p.address else {
                continue;
            };
            if done.contains_key(&p.key()) || left_out(p).is_some() {
                continue;
            }
            eprintln!(
                "{} ({}): {address}",
                p.key(),
                p.class.as_deref().unwrap_or("?")
            );
            let d = match self.court_case(p, address).await? {
                Ok((case, recording)) => {
                    eprintln!("  {}: {}", case.chosen_by, case.recorded);
                    Progress {
                        key: p.key(),
                        case: Some(case),
                        txs: recording
                            .txs
                            .values()
                            .map(|t| (t.txid.clone(), compact(t)))
                            .collect(),
                        outspends: recording.outspends,
                        excluded: None,
                    }
                }
                Err(reason) => {
                    eprintln!("  left out: {reason}");
                    Progress {
                        key: p.key(),
                        case: None,
                        txs: BTreeMap::new(),
                        outspends: BTreeMap::new(),
                        excluded: Some(reason),
                    }
                }
            };
            let mut line = serde_json::to_string(&d).map_err(|e| e.to_string())?;
            line.push('\n');
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&progress)
                .and_then(|mut f| f.write_all(line.as_bytes()))
                .map_err(|e| format!("{}: {e}", progress.display()))?;
            done.insert(d.key.clone(), d);
        }
        // File the results in the population's order: the pool keeps the first reading of
        // each transaction and spend; a case that read one differently keeps its own.
        let mut cases = Vec::new();
        let mut excluded = Vec::new();
        let mut pool = Pool::default();
        for p in &population {
            if p.address.is_none() {
                excluded.push(Exclusion {
                    key: p.key(),
                    reason: "not a Bitcoin address".into(),
                });
                continue;
            }
            if let Some(reason) = left_out(p) {
                excluded.push(Exclusion {
                    key: p.key(),
                    reason: reason.into(),
                });
                continue;
            }
            let d = done
                .remove(&p.key())
                .ok_or(format!("{}: no result", p.key()))?;
            match (d.case, d.excluded) {
                (Some(mut case), None) => {
                    file(&mut pool, &mut case, d.txs, d.outspends);
                    cases.push(case);
                }
                (None, Some(reason)) => excluded.push(Exclusion {
                    key: p.key(),
                    reason,
                }),
                _ => return Err(format!("{}: neither a case nor left out", p.key())),
            }
        }
        // Then the other documented transfers and the receipt survey (kept in a second file).
        let extra = self.court_extra(&documents, &population, &cases).await?;
        let mut transfers = Vec::new();
        for e in extra {
            if let Some(mut t) = e.transfer {
                file(&mut pool, &mut t, e.txs, e.outspends);
                transfers.push(t);
            } else if let Some(survey) = e.survey {
                let key = e.key.trim_start_matches("survey ");
                let case = cases
                    .iter_mut()
                    .find(|c| c.key() == key)
                    .ok_or(format!("{}: no such case", e.key))?;
                case.survey = survey;
                for (k, c) in e.txs {
                    match pool.txs.get(&k) {
                        Some(old) if *old != c => {
                            return Err(format!("{k}: read differently by the survey"));
                        }
                        Some(_) => {}
                        None => {
                            pool.txs.insert(k, c);
                        }
                    }
                }
            }
        }
        let corpus = CourtCorpus {
            read: today(),
            documents,
            population,
            cases,
            excluded,
            transfers,
            pool,
        };
        let sha = write_gz(COURT, &corpus);
        eprintln!(
            "court: {} properties, {} cases, {} left out, {} other documented transfers, {} \
             receipts surveyed; {COURT} {sha}",
            corpus.population.len(),
            corpus.cases.len(),
            corpus.excluded.len(),
            corpus.transfers.len(),
            corpus.cases.iter().map(|c| c.survey.len()).sum::<usize>()
        );
        Ok(())
    }

    /// An address's counts and whole history, as both hosts give them (read again while a
    /// busy address moves): `Ok(Err(why))` when they cannot be read the same.
    async fn whole_history(
        &self,
        a: &Address,
    ) -> Result<Result<Vec<(SummaryEntry, Option<UtxoTx>)>, String>, String> {
        let mut last = String::new();
        for _attempt in 0..3 {
            let s = match self.agreed_summary(a).await? {
                Ok(s) => s,
                Err(e) => return Ok(Err(format!("data disagreement: {e}"))),
            };
            match self.history(a, s.tx_count).await {
                Ok(h) => return Ok(Ok(h)),
                Err(e) => {
                    last = e;
                    eprintln!("  again: {last}");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
        Ok(Err(format!("history not read whole: {last}")))
    }

    /// After the cases: the first documented transfers checked against the receipts the cases
    /// were traced from (the rule that finds them must still find those), the other
    /// documented transfers traced as a case is, and each exchange account's receipts
    /// surveyed (the receipts the fixed rule looks at, and what spent their coins there). Kept
    /// as it goes in a second progress file.
    async fn court_extra(
        &self,
        documents: &[SourceFile],
        population: &[Property],
        cases: &[CourtCase],
    ) -> Result<Vec<Extra>, String> {
        let progress = extra_progress_path(documents);
        let mut done: BTreeMap<String, Extra> = BTreeMap::new();
        if let Ok(text) = std::fs::read_to_string(&progress) {
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                let d: Extra = serde_json::from_str(line).map_err(|e| e.to_string())?;
                done.insert(d.key.clone(), d);
            }
            eprintln!("{}: {} done", progress.display(), done.len());
        }
        let keep = |e: &Extra| -> Result<(), String> {
            let mut line = serde_json::to_string(e).map_err(|e| e.to_string())?;
            line.push('\n');
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&progress)
                .and_then(|mut f| f.write_all(line.as_bytes()))
                .map_err(|e| format!("{}: {e}", progress.display()))
        };
        let mut histories: BTreeMap<String, Vec<(SummaryEntry, Option<UtxoTx>)>> = BTreeMap::new();
        let mut out = Vec::new();
        let property = |doc: &str, dp: u32| {
            population
                .iter()
                .find(|p| p.doc == doc && p.dp == dp)
                .ok_or(format!("{doc} DP{dp} is not in the population"))
        };

        // The first documented transfers: the cases were traced from what the rule finds.
        for d in DOCUMENTED {
            let key = format!("check {} DP{}", d.doc, d.dp);
            if done.contains_key(&key) {
                continue;
            }
            let p = property(d.doc, d.dp)?;
            let Some(case) = cases.iter().find(|c| c.key() == p.key()) else {
                continue;
            };
            let a = btc(&case.address)?;
            let hist = match histories.get(&case.address) {
                Some(h) => h.clone(),
                None => {
                    let h = self.whole_history(&a).await??;
                    histories.insert(case.address.clone(), h.clone());
                    h
                }
            };
            let found = self.documented_receipt(&hist, &a, d.at, d.sats).await?;
            let from_it = !case.chosen_by.starts_with("the fixed rule");
            match (&found, from_it) {
                (Ok(r), true) if *r == case.receipt => {}
                (Err(_), false) => {}
                _ => {
                    return Err(format!(
                        "{}: the documented transfer rule now gives {found:?}, the case was \
                         traced from {} ({}): delete the progress files and rebuild",
                        p.key(),
                        case.receipt,
                        case.chosen_by
                    ));
                }
            }
            let e = Extra {
                key,
                transfer: None,
                survey: None,
                txs: BTreeMap::new(),
                outspends: BTreeMap::new(),
            };
            keep(&e)?;
            done.insert(e.key.clone(), e);
        }

        // The other documented transfers, traced as a case is.
        for o in OTHER_DOCUMENTED {
            let key = format!("transfer {} DP{} {} {}", o.doc, o.dp, o.at, o.sats);
            if let Some(e) = done.remove(&key) {
                out.push(e);
                continue;
            }
            let p = property(o.doc, o.dp)?;
            let address = p
                .address
                .clone()
                .ok_or(format!("{} is not a Bitcoin address", p.key()))?;
            let a = btc(&address)?;
            let hist = match histories.get(&address) {
                Some(h) => h.clone(),
                None => {
                    let h = self.whole_history(&a).await??;
                    histories.insert(address.clone(), h.clone());
                    h
                }
            };
            let receipt = self
                .documented_receipt(&hist, &a, o.at, o.sats)
                .await?
                .map_err(|why| format!("{key} ({}): {why}: read the complaint again", o.which))?;
            eprintln!("{key}: {receipt}");
            let (case, recording) = self
                .trace_receipt(
                    p,
                    &address,
                    receipt,
                    o.which.to_string(),
                    Some(o.words.to_string()),
                )
                .await?
                .map_err(|why| format!("{key}: {why}"))?;
            eprintln!("  {}", case.recorded);
            let e = Extra {
                key,
                transfer: Some(case),
                survey: None,
                txs: recording
                    .txs
                    .values()
                    .map(|t| (t.txid.clone(), compact(t)))
                    .collect(),
                outspends: recording.outspends,
            };
            keep(&e)?;
            out.push(e);
        }

        // Each exchange account's receipts.
        for case in cases {
            let p = property(&case.doc, case.dp)?;
            if p.class.as_deref() != Some("account") {
                continue;
            }
            let key = format!("survey {}", case.key());
            if let Some(e) = done.remove(&key) {
                out.push(e);
                continue;
            }
            let a = btc(&case.address)?;
            let hist = match histories.get(&case.address) {
                Some(h) => h.clone(),
                None => {
                    let h = self.whole_history(&a).await??;
                    histories.insert(case.address.clone(), h.clone());
                    h
                }
            };
            let mut survey = Vec::new();
            let mut txs = BTreeMap::new();
            for (e, _) in hist
                .iter()
                .filter(|(e, _)| e.value > 0)
                .take(RECEIPTS_LOOKED_AT)
            {
                let left = |why: String| SurveyedReceipt {
                    receipt: e.txid.clone(),
                    spending: Vec::new(),
                    left_out: Some(why),
                };
                let tx = match self.agreed_tx(&e.txid).await? {
                    Ok(t) => t,
                    Err(d) => {
                        survey.push(left(format!("data disagreement: {d}")));
                        continue;
                    }
                };
                if spends(&tx, &case.address) || !pays(&tx, &case.address) {
                    continue;
                }
                let spent = match self.agreed_outspends(&e.txid).await? {
                    Ok(s) => s,
                    Err(d) => {
                        survey.push(left(format!("data disagreement: {d}")));
                        continue;
                    }
                };
                let mut spending: Vec<String> = Vec::new();
                let mut all = true;
                for o in tx.outputs.iter().filter(|o| o.address.as_ref() == Some(&a)) {
                    match spent.get(o.index as usize) {
                        Some(s) if s.spent && s.block.is_some() => match &s.spending_txid {
                            Some(t) if !spending.contains(t) => spending.push(t.clone()),
                            Some(_) => {}
                            None => all = false,
                        },
                        _ => all = false,
                    }
                }
                if !all {
                    survey.push(left(
                        "a coin it paid there is not spent in a confirmed transaction".into(),
                    ));
                    continue;
                }
                let mut read = BTreeMap::new();
                let mut differ = None;
                for t in &spending {
                    match self.agreed_tx(t).await? {
                        Ok(x) => {
                            read.insert(t.clone(), compact(&x));
                        }
                        Err(d) => differ = Some(d),
                    }
                }
                if let Some(d) = differ {
                    survey.push(left(format!("data disagreement: {d}")));
                    continue;
                }
                txs.extend(read);
                survey.push(SurveyedReceipt {
                    receipt: e.txid.clone(),
                    spending,
                    left_out: None,
                });
            }
            eprintln!(
                "{key}: {} receipts, {} spending transactions",
                survey.len(),
                txs.len()
            );
            let e = Extra {
                key,
                transfer: None,
                survey: Some(survey),
                txs,
                outspends: BTreeMap::new(),
            };
            keep(&e)?;
            out.push(e);
        }
        Ok(out)
    }

    /// The case for one court-documented address: `Ok(Err(reason))` when it is left out.
    async fn court_case(
        &self,
        p: &Property,
        address: &str,
    ) -> Result<Result<(CourtCase, Recording), String>, String> {
        let a = btc(address)?;
        // A busy address can move while its history is read: read both again.
        let mut hist = None;
        let mut last = String::new();
        for _attempt in 0..3 {
            let s = match self.agreed_summary(&a).await? {
                Ok(s) => s,
                Err(e) => return Ok(Err(format!("data disagreement: {e}"))),
            };
            if s.tx_count == 0 {
                return Ok(Err("never used: no transaction".into()));
            }
            if s.spent_outputs == 0 {
                return Ok(Err(
                    "never spent: nothing it received was spent, so no trace can pass it".into(),
                ));
            }
            match self.history(&a, s.tx_count).await {
                Ok(h) => {
                    hist = Some(h);
                    break;
                }
                Err(e) => {
                    last = e;
                    eprintln!("  again: {last}");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
        let Some(hist) = hist else {
            return Ok(Err(format!("history not read whole: {last}")));
        };
        // The receipt R: the transfer the complaint documents, when it documents one and it is
        // among the address's receipts; else the fixed rule.
        let documented = DOCUMENTED.iter().find(|d| d.doc == p.doc && d.dp == p.dp);
        let mut chosen = None;
        let mut not_found = String::new();
        if let Some(d) = documented {
            match self.documented_receipt(&hist, &a, d.at, d.sats).await? {
                Ok(one) => {
                    chosen = Some((
                        one,
                        format!(
                            "the transfer the complaint documents (the first of {} it documents into the address)",
                            d.of
                        ),
                    ));
                }
                Err(why) => not_found = why,
            }
        }
        let (receipt, chosen_by) = match chosen {
            Some(c) => c,
            None => {
                let (r, rule) = match self.fixed_rule(&hist, address, &a).await? {
                    Ok(x) => x,
                    Err(why) => return Ok(Err(why)),
                };
                let by = if documented.is_some() {
                    format!(
                        "the fixed rule ({rule}); the documented transfer was not used: {not_found}"
                    )
                } else {
                    format!("the fixed rule ({rule})")
                };
                (r, by)
            }
        };
        self.trace_receipt(
            p,
            address,
            receipt,
            chosen_by,
            documented.map(|d| d.words.to_string()),
        )
        .await
    }

    /// The receipt paying exactly `sats` to the address, without spending from it, in a block
    /// from the stated minute to `DOCUMENTED_MINUTES` later, whose coin there was spent:
    /// `Ok(Err(why))` unless there is exactly one.
    async fn documented_receipt(
        &self,
        hist: &[(SummaryEntry, Option<UtxoTx>)],
        a: &Address,
        at: &str,
        sats: u64,
    ) -> Result<Result<String, String>, String> {
        let mut found = Vec::new();
        // The history's times narrow it down; the transactions themselves decide.
        for (e, _) in hist
            .iter()
            .filter(|(e, _)| e.value > 0 && e.time.is_none_or(|t| at_or_after(t, at)))
        {
            let tx = match self.agreed_tx(&e.txid).await? {
                Ok(t) => t,
                Err(x) => return Ok(Err(format!("data disagreement: {x}"))),
            };
            if !tx.block.as_ref().is_some_and(|b| at_or_after(b.time, at))
                || spends(&tx, a.as_str())
            {
                continue;
            }
            if tx
                .outputs
                .iter()
                .any(|o| o.address.as_ref() == Some(a) && o.value == sats)
            {
                found.push(tx.txid.clone());
            }
        }
        Ok(match found.as_slice() {
            [one] => match self.receipt_spent(one, a).await? {
                Ok(()) => Ok(one.clone()),
                Err(why) => Err(format!("the documented transfer {one}: {why}")),
            },
            [] => Err(format!(
                "no receipt of exactly {sats} sats in a block from {at} UTC to {DOCUMENTED_MINUTES} minutes later"
            )),
            many => Err(format!("{} receipts match it", many.len())),
        })
    }

    /// The trace from a receipt R of the address, as a case is traced: from R's largest input,
    /// recorded from both hosts, every fact read again and the replay the same.
    async fn trace_receipt(
        &self,
        p: &Property,
        address: &str,
        receipt: String,
        chosen_by: String,
        documented: Option<String>,
    ) -> Result<Result<(CourtCase, Recording), String>, String> {
        let receipt_tx = match self.agreed_tx(&receipt).await? {
            Ok(t) => t,
            Err(x) => return Ok(Err(format!("data disagreement: {x}"))),
        };
        let Some((seed_txid, seed_vout, _)) = seed_of(&receipt_tx) else {
            return Ok(Err(format!("the receipt {receipt} spends no earlier coin")));
        };
        let seed = Seed::Output {
            txid: seed_txid,
            vout: seed_vout,
        };
        let config = court_config();
        let live = ct_providers::default_bitcoin_provider().map_err(|e| e.to_string())?;
        let mut last = String::new();
        for _attempt in 0..3 {
            let rec = Recorder::new(&live);
            let report = trace_bitcoin(&rec, &NoLabels, seed.clone(), config.clone(), &mut |_| {})
                .await
                .map_err(|e| format!("{}: the trace failed: {e}", p.key()))?;
            let recording = rec.into_recording();
            if let Err(e) = self.check_recording(&recording).await? {
                last = e;
                eprintln!("  again: {last}");
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
            // The recording alone must give the same trace.
            let replay = Replay::new(recording.clone());
            let again = trace_bitcoin(
                &replay,
                &NoLabels,
                seed.clone(),
                config.clone(),
                &mut |_| {},
            )
            .await
            .map_err(|e| format!("{}: the replay failed: {e}", p.key()))?;
            if !replay.misses().is_empty() {
                return Err(format!(
                    "{}: the recording lacks {:?}",
                    p.key(),
                    replay.misses()
                ));
            }
            if serde_json::to_value(&again).unwrap() != serde_json::to_value(&report).unwrap() {
                return Err(format!(
                    "{}: the replay differs from the live trace",
                    p.key()
                ));
            }
            let spending = spending_of(&recording, &receipt, address);
            let decided = at_address(&report, address, &receipt, &spending);
            for t in recording.txs.values() {
                if expand(&compact(t)) != *t {
                    return Err(format!("{}: the compact form loses data", t.txid));
                }
            }
            let case = CourtCase {
                doc: p.doc.clone(),
                dp: p.dp,
                address: address.to_string(),
                receipt: receipt.clone(),
                chosen_by: chosen_by.clone(),
                documented: documented.clone(),
                seed,
                config,
                txs: recording.txs.keys().cloned().collect(),
                outspends: recording.outspends.keys().cloned().collect(),
                summaries: recording.summaries.clone(),
                own_txs: BTreeMap::new(),
                own_outspends: BTreeMap::new(),
                recorded: decided.describe(),
                survey: Vec::new(),
            };
            return Ok(Ok((case, recording)));
        }
        Ok(Err(format!("data disagreement: {last}")))
    }

    /// Whether every coin `receipt` paid to the address was spent in a confirmed transaction
    /// (both hosts agreeing): `Ok(Err(why))` when not.
    async fn receipt_spent(
        &self,
        receipt: &str,
        a: &Address,
    ) -> Result<Result<(), String>, String> {
        let tx = match self.agreed_tx(receipt).await? {
            Ok(t) => t,
            Err(d) => return Ok(Err(format!("data disagreement: {d}"))),
        };
        let spent = match self.agreed_outspends(receipt).await? {
            Ok(s) => s,
            Err(d) => return Ok(Err(format!("data disagreement: {d}"))),
        };
        let all_spent = tx
            .outputs
            .iter()
            .filter(|o| o.address.as_ref() == Some(a))
            .all(|o| {
                spent
                    .get(o.index as usize)
                    .is_some_and(|s| s.spent && s.block.is_some())
            });
        Ok(if all_spent {
            Ok(())
        } else {
            Err("its coin there is not spent in a confirmed transaction".into())
        })
    }

    /// The fixed rule for the receipt R when the complaint documents no transfer: among the
    /// address's first receipts (oldest first) that pay it without spending from it and whose
    /// coin there was spent and confirmed, the oldest where that coin is R's largest output
    /// (the engine follows the largest first), else the oldest. `Ok(Err(why))`: none.
    async fn fixed_rule(
        &self,
        hist: &[(SummaryEntry, Option<UtxoTx>)],
        address: &str,
        a: &Address,
    ) -> Result<Result<(String, &'static str), String>, String> {
        let mut first = None;
        for (e, _) in hist
            .iter()
            .filter(|(e, _)| e.value > 0)
            .take(RECEIPTS_LOOKED_AT)
        {
            let tx = match self.agreed_tx(&e.txid).await? {
                Ok(t) => t,
                Err(d) => return Ok(Err(format!("data disagreement: {d}"))),
            };
            if spends(&tx, address) || !pays(&tx, address) {
                continue;
            }
            match self.receipt_spent(&e.txid, a).await? {
                Ok(()) => {}
                Err(why) if why.starts_with("data disagreement") => return Ok(Err(why)),
                Err(_) => continue,
            }
            let top = tx
                .outputs
                .iter()
                .filter(|o| o.script_type.is_spendable())
                .map(|o| o.value)
                .max()
                .unwrap_or(0);
            first.get_or_insert(e.txid.clone());
            if tx
                .outputs
                .iter()
                .any(|o| o.address.as_ref() == Some(a) && o.value == top)
            {
                return Ok(Ok((
                    e.txid.clone(),
                    "oldest spent receipt where it is the largest output",
                )));
            }
        }
        Ok(match first {
            Some(t) => Ok((t, "oldest spent receipt; never the largest output")),
            None => Err(format!(
                "none of its first {RECEIPTS_LOOKED_AT} receipts was spent"
            )),
        })
    }

    /// Every fact a recording holds, read again from both hosts: all three must agree.
    async fn check_recording(&self, r: &Recording) -> Result<Result<(), String>, String> {
        for (txid, t) in &r.txs {
            match self.agreed_tx(txid).await? {
                Ok(x) if x == *t => {}
                Ok(_) => return Ok(Err(format!("transaction {txid} changed since it was read"))),
                Err(e) => return Ok(Err(e)),
            }
        }
        for (txid, s) in &r.outspends {
            match self.agreed_outspends(txid).await? {
                Ok(x) if x == *s => {}
                Ok(_) => {
                    return Ok(Err(format!(
                        "spends of {txid} changed since they were read"
                    )));
                }
                Err(e) => return Ok(Err(e)),
            }
        }
        for (addr, s) in &r.summaries {
            let recent = self
                .counts
                .lock()
                .unwrap()
                .get(addr)
                .filter(|(at, _)| at.elapsed() < COUNTS_REUSED)
                .map(|(_, x)| confirmed(x) == confirmed(s));
            if recent == Some(true) {
                continue;
            }
            let a = btc(addr)?;
            match self.agreed_summary(&a).await? {
                Ok(x) if confirmed(&x) == confirmed(s) => {}
                Ok(x) => {
                    return Ok(Err(format!(
                        "counts of {addr} moved: {:?} when traced, {:?} now",
                        confirmed(s),
                        confirmed(&x)
                    )));
                }
                Err(e) => return Ok(Err(e)),
            }
        }
        Ok(Ok(()))
    }
}

/// Why a property is left out without reading the chain: the table says so for its range.
fn left_out(p: &Property) -> Option<&'static str> {
    SAID.iter()
        .find(|s| s.doc == p.doc && (s.first..=s.last).contains(&p.dp))
        .map(|s| s.left_out)
        .filter(|r| !r.is_empty())
}

/// One property's result, kept while the court part runs.
#[derive(Serialize, Deserialize)]
struct Progress {
    key: String,
    case: Option<CourtCase>,
    txs: BTreeMap<String, CTx>,
    outspends: BTreeMap<String, Vec<OutputSpend>>,
    excluded: Option<String>,
}

/// What the court part's second step keeps as it goes: a first documented transfer checked,
/// another documented transfer traced (with its recording), or an account's receipt survey
/// (with the spending transactions).
#[derive(Serialize, Deserialize)]
struct Extra {
    key: String,
    #[serde(default)]
    transfer: Option<CourtCase>,
    #[serde(default)]
    survey: Option<Vec<SurveyedReceipt>>,
    txs: BTreeMap<String, CTx>,
    outspends: BTreeMap<String, Vec<OutputSpend>>,
}

/// Files a traced case's recording in the pool: the pool keeps the first reading of each
/// transaction and spend; a case that read one differently keeps its own.
fn file(
    pool: &mut Pool,
    case: &mut CourtCase,
    txs: BTreeMap<String, CTx>,
    outspends: BTreeMap<String, Vec<OutputSpend>>,
) {
    for (k, c) in txs {
        match pool.txs.get(&k) {
            Some(old) if *old != c => {
                case.own_txs.insert(k, c);
            }
            Some(_) => {}
            None => {
                pool.txs.insert(k, c);
            }
        }
    }
    for (k, sp) in outspends {
        match pool.outspends.get(&k) {
            Some(old) if *old != sp => {
                case.own_outspends.insert(k, sp);
            }
            Some(_) => {}
            None => {
                pool.outspends.insert(k, sp);
            }
        }
    }
}

/// Where the court part's second step keeps its results: named by the first step's file and
/// what the second step reads.
fn extra_progress_path(documents: &[SourceFile]) -> std::path::PathBuf {
    let mut basis = progress_path(documents).display().to_string();
    basis.push_str(&format!("/extra v1/{DOCUMENTED_MINUTES}"));
    for o in OTHER_DOCUMENTED {
        basis.push_str(&format!("/{} {} {} {}", o.doc, o.dp, o.at, o.sats));
    }
    std::env::temp_dir().join(format!(
        "ct-error-rates-court-extra-{}.jsonl",
        &sha256_hex(basis.as_bytes())[..16]
    ))
}

/// Where the court part keeps its results while it runs: named by the documents and the rules
/// the cases are made by, so a changed rule or document starts afresh.
fn progress_path(documents: &[SourceFile]) -> std::path::PathBuf {
    let mut basis = serde_json::to_string(&court_config()).unwrap();
    for d in documents {
        basis.push_str(&d.sha256);
    }
    basis.push_str(&format!("{RECEIPTS_LOOKED_AT}/{COUNT_ATTEMPTS}/v2"));
    for d in DOCUMENTED {
        basis.push_str(&format!("/{} {} {} {}", d.doc, d.dp, d.at, d.sats));
    }
    for s in SAID {
        basis.push_str(&format!("/{} {}-{} {}", s.doc, s.first, s.last, s.class));
    }
    std::env::temp_dir().join(format!(
        "ct-error-rates-court-{}.jsonl",
        &sha256_hex(basis.as_bytes())[..16]
    ))
}

impl Builder {
    // ---- Busy-wallet detection: Bitfinex's list ----

    async fn bitfinex(&self) -> Result<(), String> {
        let bytes = self.pinned(BITFINEX.url, BITFINEX.sha256).await?;
        let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
        let mut population = Vec::new();
        let mut cases = Vec::new();
        let mut excluded = Vec::new();
        for (k, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let n = k + 1;
            population.push(WalletLine {
                line: n,
                text: line.to_string(),
            });
            let key = format!("line {n}");
            let Some((addr, label)) = line.split_once(" - ") else {
                excluded.push(Exclusion {
                    key,
                    reason: "no address and label".into(),
                });
                continue;
            };
            let label = label.trim();
            let lower = label.to_lowercase();
            // Wallets on the Bitcoin chain: bitcoin itself and the Omni Layer (tokens carried by
            // Bitcoin transactions). Bitcoin Cash, Bitcoin SV and Liquid share address formats
            // but are other chains.
            let holds = if lower.starts_with("btc ") {
                "bitcoin"
            } else if lower.contains("omni") {
                "Omni Layer tokens"
            } else {
                excluded.push(Exclusion {
                    key,
                    reason: format!("another chain ({label})"),
                });
                continue;
            };
            let role = if lower.contains(" hot ") {
                "hot"
            } else if lower.contains(" cold ") {
                "cold"
            } else {
                excluded.push(Exclusion {
                    key,
                    reason: format!("no hot or cold mark ({label})"),
                });
                continue;
            };
            let a = match Address::parse(Chain::Bitcoin, addr.trim()) {
                Ok(a) => a,
                Err(e) => {
                    excluded.push(Exclusion {
                        key,
                        reason: format!("not a Bitcoin address: {e}"),
                    });
                    continue;
                }
            };
            match self.agreed_summary(&a).await? {
                Ok(summary) => {
                    eprintln!("{a} ({role}, {holds}): {:?}", confirmed(&summary));
                    cases.push(BusyCase {
                        line: n,
                        address: a.as_str().to_string(),
                        role: role.into(),
                        holds: holds.into(),
                        summary,
                    });
                }
                Err(e) => excluded.push(Exclusion {
                    key,
                    reason: format!("data disagreement: {e}"),
                }),
            }
        }
        let corpus = BitfinexCorpus {
            read: today(),
            source: SourceFile {
                id: BITFINEX.id.into(),
                url: BITFINEX.url.into(),
                sha256: BITFINEX.sha256.into(),
                dated: BITFINEX.dated.into(),
            },
            population,
            cases,
            excluded,
        };
        let sha = write_gz(corpus::BITFINEX, &corpus);
        eprintln!(
            "bitfinex: {} lines, {} cases; {} {sha}",
            corpus.population.len(),
            corpus.cases.len(),
            corpus::BITFINEX
        );
        Ok(())
    }
}

impl Builder {
    // ---- Busy-wallet detection on Ethereum and Tron: Bitfinex's list (ADR-0035 B.7) ----

    async fn bitfinex_accounts(&self) -> Result<(), String> {
        use ct_providers::AccountProvider;
        use ct_verify::account::FactSource;
        let bytes = self.pinned(BITFINEX.url, BITFINEX.sha256).await?;
        let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
        let alchemy_key = std::env::var("CT_ALCHEMY_KEY")
            .ok()
            .filter(|k| k.trim().len() >= 8);
        let infura_key = std::env::var("CT_INFURA_KEY")
            .ok()
            .filter(|k| k.trim().len() >= 8);
        let (Some(alchemy_key), Some(infura_key)) = (alchemy_key, infura_key) else {
            return Err(
                "set CT_ALCHEMY_KEY and CT_INFURA_KEY (Ethereum is read with the \
                        app's reader and checked on Infura)"
                    .into(),
            );
        };
        let http = ct_providers::default_http_client().map_err(|e| e.to_string())?;
        let k = alchemy_key.trim().to_string();
        let eth = ct_providers::evm_provider(
            Chain::Ethereum,
            http.clone(),
            std::sync::Arc::new(move || Some(k.clone())),
        )
        .expect("Ethereum");
        let eth_sources: Vec<Box<dyn FactSource>> = vec![
            Box::new(ct_verify::account::eth::EthRpc::infura(
                infura_key.trim().to_string(),
                http.clone(),
            )),
            Box::new(ct_verify::account::eth::EthRpc::publicnode(http.clone())),
        ];
        // Keyless on Tron (the app's reader without the optional keys).
        let tron = ct_providers::tron_provider(http.clone());
        let tron_sources: Vec<Box<dyn FactSource>> = vec![
            Box::new(ct_verify::account::tron::TronNode::trongrid(http.clone())),
            Box::new(ct_verify::account::tron::Tronscan::mainnet(http)),
        ];
        let mut population = Vec::new();
        let mut cases = Vec::new();
        let mut excluded = Vec::new();
        for (k, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let n = k + 1;
            population.push(WalletLine {
                line: n,
                text: line.to_string(),
            });
            let key = format!("line {n}");
            let Some((addr, label)) = line.split_once(" - ") else {
                excluded.push(Exclusion {
                    key,
                    reason: "no address and label".into(),
                });
                continue;
            };
            let label = label.trim();
            let lower = label.to_lowercase();
            // Ethereum: "ETH/ERC20 … wallet" (ether and its tokens). Tron: "Tron TRX/TRC10/TRC20
            // … wallet". Ethereum Classic, Polygon and the rest share address formats with
            // these but are other chains.
            let chain = if lower.starts_with("eth/erc20 ") {
                Chain::Ethereum
            } else if lower.starts_with("tron trx") {
                Chain::Tron
            } else if lower.starts_with("btc ") || lower.contains("omni") {
                excluded.push(Exclusion {
                    key,
                    reason: format!("the Bitcoin chain, measured from bitfinex.json.gz ({label})"),
                });
                continue;
            } else {
                excluded.push(Exclusion {
                    key,
                    reason: format!("another chain ({label})"),
                });
                continue;
            };
            let role = if lower.contains(" hot ") {
                "hot"
            } else if lower.contains(" cold ") {
                "cold"
            } else {
                excluded.push(Exclusion {
                    key,
                    reason: format!("no hot or cold mark ({label})"),
                });
                continue;
            };
            let a = match Address::parse(chain, addr.trim()) {
                Ok(a) => a,
                Err(e) => {
                    excluded.push(Exclusion {
                        key,
                        reason: format!("not an address on that chain: {e}"),
                    });
                    continue;
                }
            };
            let (reader, sources): (&dyn AccountProvider, &[Box<dyn FactSource>]) =
                if chain == Chain::Ethereum {
                    (&eth, &eth_sources)
                } else {
                    (&tron, &tron_sources)
                };
            let tip = retry(|| reader.tip_height()).await?;
            let summary = match retry(|| reader.account(&a)).await {
                Ok(s) => s,
                Err(e) => {
                    excluded.push(Exclusion {
                        key,
                        reason: format!("the reader could not read it: {e}"),
                    });
                    continue;
                }
            };
            let recording = ct_trace::account::testing::AccountRecording {
                chain: Some(chain),
                accounts: BTreeMap::from([(a.as_str().to_string(), summary.clone())]),
                tip_height: Some(tip),
                history_source: Some(reader.history_source()),
                tx_source: Some(reader.name().to_string()),
                ..Default::default()
            };
            let refs: Vec<&dyn FactSource> = sources.iter().map(|s| s.as_ref()).collect();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let v =
                ct_verify::account::verify_account_recording(&recording, &refs, now, &mut |_| {})
                    .await;
            let wrong: Vec<String> = v
                .findings
                .iter()
                .filter(|f| f.severity == ct_verify::Severity::Mismatch)
                .map(|f| f.detail.clone())
                .collect();
            eprintln!(
                "{a} ({chain:?}, {role}): {} transactions{}, {} token transfers{}; {} finding(s)",
                summary.tx_count,
                if summary.tx_count_at_least { "+" } else { "" },
                summary.token_transfer_count,
                if summary.token_transfer_count_at_least {
                    "+"
                } else {
                    ""
                },
                v.findings.len()
            );
            if !wrong.is_empty() {
                excluded.push(Exclusion {
                    key,
                    reason: format!(
                        "a second source contradicts the reader: {}",
                        wrong.join("; ")
                    ),
                });
                continue;
            }
            cases.push(AccountBusyCase {
                line: n,
                chain,
                address: a.as_str().to_string(),
                role: role.into(),
                label: label.to_string(),
                summary,
                read_from: reader.name().to_string(),
                tip,
                checked_by: v.sources.clone(),
                notes: v
                    .findings
                    .iter()
                    .map(|f| format!("{:?}: {}", f.severity, f.detail))
                    .chain(v.gaps.iter().map(|g| format!("gap: {g}")))
                    .collect(),
            });
        }
        let corpus = AccountBusyCorpus {
            read: today(),
            source: SourceFile {
                id: BITFINEX.id.into(),
                url: BITFINEX.url.into(),
                sha256: BITFINEX.sha256.into(),
                dated: BITFINEX.dated.into(),
            },
            population,
            cases,
            excluded,
        };
        let sha = write_gz(corpus::BITFINEX_ACCOUNTS, &corpus);
        eprintln!(
            "bitfinex-accounts: {} lines, {} cases; {} {sha}",
            corpus.population.len(),
            corpus.cases.len(),
            corpus::BITFINEX_ACCOUNTS
        );
        Ok(())
    }
}

/// Attachment A's entries ("Funds associated with the following virtual currency addresses and
/// accounts"), numbered 1 to `count`, from the complaint's text.
fn attachment_a(text: &str, count: u32) -> Result<Vec<(u32, String)>, String> {
    let start = text
        .find("PROPERTY TO BE FORFEITED")
        .ok_or("no \"PROPERTY TO BE FORFEITED\"")?;
    let mut out = Vec::new();
    for line in text[start..].lines() {
        let t = line.trim();
        let Some((n, rest)) = t.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(n) = n.parse::<u32>() else {
            continue;
        };
        if n != out.len() as u32 + 1 {
            continue;
        }
        out.push((n, rest.trim().to_string()));
    }
    if out.len() as u32 != count {
        return Err(format!(
            "Attachment A: {} entries read, the complaint lists {count}",
            out.len()
        ));
    }
    Ok(out)
}

/// The HTTP client retries rate limits and server errors; a few more tries for the rest, and
/// long pauses when a host still refuses (free hosts limit over long windows).
async fn retry<T, F, Fut>(mut f: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, ct_providers::ProviderError>>,
{
    let mut last = String::new();
    let mut limited = 0u64;
    let mut other = 0u64;
    while other < 4 && limited < 6 {
        match f().await {
            Ok(v) => return Ok(v),
            Err(ct_providers::ProviderError::RateLimited(host)) => {
                limited += 1;
                last = format!("rate limited by {host}");
                eprintln!("  {last}: pausing {} s", 120 * limited);
                tokio::time::sleep(Duration::from_secs(120 * limited)).await;
            }
            Err(e) => {
                other += 1;
                last = e.to_string();
                tokio::time::sleep(Duration::from_secs(10 * other)).await;
            }
        }
    }
    Err(last)
}
