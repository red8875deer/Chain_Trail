//! The account scenario sets (ADR-0035 A.14): real transactions on Ethereum, Arbitrum One,
//! OP Mainnet, Base and Tron, each reaching a named engine path, found by a fixed query
//! written down here before any was run, traced with the app's defaults for labels and
//! address checks (both on) and the short settings, and admitted by the rules of A.5.
//!
//! Each scenario names a query (the transfers into or out of a stated address from a stated
//! block, oldest first, as Alchemy's `alchemy_getAssetTransfers` or TronGrid's account lists
//! give them; or, for two scenarios, a stated two-step query) and a rule that turns each
//! transfer found into a seed. Its candidates are taken in the query's order, at most
//! [`MAX_CANDIDATES`]; the first whose trace reaches the scenario's path and passes admission
//! is admitted, and every candidate considered is listed in the manifest with its outcome. A
//! wrong fact stops the run, as for every set.

use super::*;
use ct_core::{BridgeProtocol, EntityCategory};
use ct_trace::LeadKind;
use ct_trace::account::AccountTraceReport;
use ct_trace::account::testing::AccountRecording;

/// Candidates a scenario considers at most, in its query's order.
pub const MAX_CANDIDATES: usize = 40;

/// The networks of the account scenario sets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Net {
    Ethereum,
    Arbitrum,
    Optimism,
    Base,
    Tron,
}

impl Net {
    pub fn chain(self) -> Chain {
        match self {
            Net::Ethereum => Chain::Ethereum,
            Net::Arbitrum => Chain::Arbitrum,
            Net::Optimism => Chain::Optimism,
            Net::Base => Chain::Base,
            Net::Tron => Chain::Tron,
        }
    }

    /// The set's directory.
    pub fn set(self) -> &'static str {
        match self {
            Net::Ethereum => "ethereum-scenarios",
            Net::Arbitrum => "arbitrum-scenarios",
            Net::Optimism => "optimism-scenarios",
            Net::Base => "base-scenarios",
            Net::Tron => "tron-scenarios",
        }
    }

    /// Blocks from a scenario's transaction to the block its trace runs as of: about 30 days
    /// (Ethereum 12 s blocks, Arbitrum One 0.25 s, OP Mainnet and Base 2 s, Tron 3 s).
    pub fn window(self) -> u64 {
        match self {
            Net::Ethereum => ETH_WINDOW,
            Net::Arbitrum => 10_368_000,
            Net::Optimism | Net::Base => 1_296_000,
            Net::Tron => TRON_WINDOW,
        }
    }

    pub fn from_set(set: &str) -> Option<Net> {
        [
            Net::Ethereum,
            Net::Arbitrum,
            Net::Optimism,
            Net::Base,
            Net::Tron,
        ]
        .into_iter()
        .find(|n| n.set() == set)
    }
}

/// An asset a query is about.
#[derive(Clone, Copy, Debug)]
pub enum Asset {
    /// The native coin (ether; transactions' own value, `external` in Alchemy's terms).
    Native,
    /// A token contract (on Tron, a TRC-20 in Base58).
    Token(&'static str),
    /// Ether a contract paid (`internal` in Alchemy's terms; Ethereum only).
    ContractEther,
}

impl Asset {
    fn token(self) -> Option<&'static str> {
        match self {
            Asset::Native | Asset::ContractEther => None,
            Asset::Token(t) => Some(t),
        }
    }
}

/// Where a scenario's candidates come from, oldest first. `from`: a block (EVM chains) or a
/// time in milliseconds (Tron, whose account lists filter by time).
#[derive(Clone, Copy, Debug)]
pub enum Query {
    /// Transfers of `asset` into `address`.
    Into {
        address: &'static str,
        asset: Asset,
        from: u64,
    },
    /// Transfers of `asset` out of `address`.
    OutOf {
        address: &'static str,
        asset: Asset,
        from: u64,
    },
    /// Ether paid into an OP Stack portal on Ethereum from Ethereum block `from`; for each
    /// payer, the first ether transfer it made on the rollup at or after the rollup block of
    /// the payment's time (2 s blocks: the latest block less the seconds between, halved).
    PortalSpend { portal: &'static str, from: u64 },
    /// Safe proxies made by `factory` (its `ProxyCreation` logs from block `from`, 2,000
    /// blocks, read from Infura); for each, the first transfer into it from its creation on.
    SafeProxies { factory: &'static str, from: u64 },
}

/// How a transfer the query found becomes the trace's seed.
#[derive(Clone, Copy, Debug)]
pub enum SeedRule {
    /// The transfer itself (its transaction, to its recipient, in its asset).
    Found,
    /// One transfer earlier: the latest transfer of the found transfer's asset into the
    /// found transfer's sender, from another address, in a block before the found
    /// transfer's. The trace starts there, so it reaches the found transfer one hop in.
    SenderBefore,
    /// Two transfers earlier: the transfer [`SeedRule::SenderBefore`] finds, and then the same
    /// rule applied to it (the latest transfer of the asset into its sender before its
    /// block). The trace starts at the payer of the found transfer's sender, so that sender
    /// is not the seed address (whose keys are never checked as deposit addresses, TRACING.md
    /// §4.5 rule 15) and is reached one hop in.
    SenderBefore2,
    /// The same for the found transfer's recipient and the given token: the latest transfer
    /// of it into the recipient, from another address, in a block before the found one's.
    RecipientBefore(&'static str),
}

/// What the trace must reach to be the scenario's (checked on the report before the live
/// check, so a candidate that does not reach it costs no checking).
#[derive(Clone, Copy, Debug)]
pub enum PathCheck {
    /// A swap decoded (`swaps` above 0).
    Swap,
    /// A swap through this contract (a flow's swap marker).
    SwapVia(&'static str),
    /// A lead at a label of category exchange that is not a deposit address.
    ExchangeLabel,
    /// A lead as a deposit address (`account.deposit_address`); `gas`: whose evidence names
    /// where its first native coin came from (rule 15 step 5).
    Deposit { gas: bool },
    /// A lead "Likely service (busy wallet)".
    Busy,
    /// A lead "Sent to a contract".
    Contract,
    /// The seed address is a Safe proxy by its code hash and no lead ends there at a
    /// contract: it was followed as a wallet.
    Safe,
    /// A bridge exit whose record is of this protocol family.
    Bridge(BridgeProtocol),
    /// A bridge exit whose record is a withdrawal to Ethereum.
    Withdrawal,
    /// Unlisted ether placed by the balance (`unlisted_placed` above 0).
    Unlisted,
    /// A lead "Brought from Ethereum".
    Brought,
}

pub struct Scenario {
    pub name: &'static str,
    pub net: Net,
    pub direction: Direction,
    pub query: Query,
    pub seed: SeedRule,
    pub path: PathCheck,
}

const ETH_FROM: u64 = 20_000_000;
const ARB_FROM: u64 = 220_000_000;
const OP_FROM: u64 = 121_000_000;
const BASE_FROM: u64 = 15_500_000;
/// 2024-06-01 00:00:00 UTC, in milliseconds.
const TRON_FROM: u64 = 1_717_200_000_000;

const USDC: &str = "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48";
const USDT: &str = "0xdac17f958d2ee523a2206206994597c13d831ec7";
const WETH: &str = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
const USDT_TRON: &str = "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t";
/// Binance's wallet 14 (labelled by `gs-binance-reserves`).
const BINANCE_ETH: &str = "0x28c6c06298d514db089934071355e5743bf21d60";
/// Binance's Tron wallet (labelled by `gs-binance-reserves`).
const BINANCE_TRON: &str = "TJDENsfBJs4RFETt1X1W8wMDc8M5XnJhCe";
/// Uniswap's SwapRouter02, at one address on Ethereum and the rollups (labelled `uniswap`).
const SWAP_ROUTER02: &str = "0x68b3465833fb72a70ecdf485e0e4c7bd8665fc45";

/// The scenarios, fixed before the first run (2026-12-11). Each is one engine path of
/// TRACING.md §4.5; the addresses are named in the comments by what they are.
pub const SCENARIOS: &[Scenario] = &[
    // ---- Ethereum ----
    // Ether swapped for a token through a router: ether paid into Uniswap's V2 router.
    Scenario {
        name: "swap-ether-token",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::Into {
            address: "0x7a250d5630b4cf539739df2c5dacb4c659f2488d",
            asset: Asset::Native,
            from: ETH_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Swap,
    },
    // A token swapped: USDC paid into Uniswap V2's USDC/WETH pair by its router for the
    // payer (the pair pays WETH, or the router ether, back).
    Scenario {
        name: "swap-token",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::Into {
            address: "0xb4e16d0168e52d35cacd2c6185b44281ec28c9dc",
            asset: Asset::Token(USDC),
            from: ETH_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Swap,
    },
    // A swap traced back: USDC the same pair paid out, traced backward through what its
    // recipient gave for it.
    Scenario {
        name: "swap",
        net: Net::Ethereum,
        direction: Direction::Backward,
        query: Query::OutOf {
            address: "0xb4e16d0168e52d35cacd2c6185b44281ec28c9dc",
            asset: Asset::Token(USDC),
            from: ETH_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Swap,
    },
    // Ether wrapped: ether paid into WETH9.
    Scenario {
        name: "weth-wrap",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::Into {
            address: WETH,
            asset: Asset::Native,
            from: ETH_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::SwapVia(WETH),
    },
    // WETH unwrapped: ether WETH9 paid out (an unwrap pays its caller), traced from the
    // recipient's last WETH received.
    Scenario {
        name: "weth-unwrap",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::OutOf {
            address: WETH,
            asset: Asset::ContractEther,
            from: ETH_FROM,
        },
        seed: SeedRule::RecipientBefore(WETH),
        path: PathCheck::SwapVia(WETH),
    },
    // A labelled exchange: USDT Binance's wallet 14 paid out, traced back to it.
    Scenario {
        name: "exchange-label",
        net: Net::Ethereum,
        direction: Direction::Backward,
        query: Query::OutOf {
            address: BINANCE_ETH,
            asset: Asset::Token(USDT),
            from: ETH_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::ExchangeLabel,
    },
    // A deposit address, ether (no gas funding is looked at for the native coin): ether
    // paid into Binance's wallet 14, traced from the payer's last ether received.
    Scenario {
        name: "deposit-ether",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::Into {
            address: BINANCE_ETH,
            asset: Asset::Native,
            from: ETH_FROM,
        },
        seed: SeedRule::SenderBefore2,
        path: PathCheck::Deposit { gas: false },
    },
    // A deposit address, a token, with its gas funding: USDT paid into the same wallet.
    Scenario {
        name: "deposit-token",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::Into {
            address: BINANCE_ETH,
            asset: Asset::Token(USDT),
            from: ETH_FROM,
        },
        seed: SeedRule::SenderBefore2,
        path: PathCheck::Deposit { gas: true },
    },
    // A busy wallet without a label: ether a busy exchange wallet the packs do not list
    // (0x7166…75d3) paid out, traced back to it. (First named 0xa9d1…3e43, which paid no
    // ether from block 20,000,000: the query found nothing, so no candidate was considered.)
    Scenario {
        name: "busy-wallet",
        net: Net::Ethereum,
        direction: Direction::Backward,
        query: Query::OutOf {
            address: "0x71660c4005ba85c37ccec55d0c4493e66fe775d3",
            asset: Asset::Native,
            from: ETH_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Busy,
    },
    // A contract endpoint: ether paid into ENS's ETHRegistrarController (no label).
    Scenario {
        name: "contract",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::Into {
            address: "0x253553366da8546fc250f225fe3d25d0c782303b",
            asset: Asset::Native,
            from: ETH_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Contract,
    },
    // A Safe followed as a wallet: the first transfer into each proxy Safe's v1.3.0 factory
    // made.
    Scenario {
        name: "safe",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::SafeProxies {
            factory: "0xa6b71e26c5e0845f74c812102ca7114b6a896ab2",
            from: ETH_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Safe,
    },
    // Bridge deposits, one per record family, each reached one hop in: ether paid into the
    // bridge's labelled contract, traced from the payer's last ether received.
    bridge(
        "bridge-op-stack",
        "0x99c9fc46f92e8a1c0dec1b1747d010903e884be1", // OP Mainnet L1StandardBridge
        Asset::Native,
        BridgeProtocol::OpStack,
    ),
    bridge(
        "bridge-arbitrum",
        "0x4dbd4fc535ac27206064b68ffcf827b0a60bab3f", // Arbitrum One delayed inbox
        Asset::Native,
        BridgeProtocol::Arbitrum,
    ),
    bridge(
        "bridge-polygon",
        "0xa0c68c638235ee32657e8f720a23cec1bfc77c77", // Polygon PoS RootChainManager
        Asset::Native,
        BridgeProtocol::PolygonPos,
    ),
    bridge(
        "bridge-scroll",
        "0xf8b1378579659d8f7ee5f3c929c2f3e332e41fd6", // Scroll L1 gateway router
        Asset::Native,
        BridgeProtocol::Scroll,
    ),
    // Added after the router's first 40 (35 payers with more than 20 movements; the other
    // 5 paid the fee of a token deposit, whose record is of the token): ether paid into
    // Scroll's L1 ETH gateway itself.
    bridge(
        "bridge-scroll-gateway",
        "0x7f2b8c31f88b6006c382775eea88297ec1e3e905", // Scroll L1 ETH gateway
        Asset::Native,
        BridgeProtocol::Scroll,
    ),
    bridge(
        "bridge-linea",
        "0xd19d4b5d358258f05d7b411e21a1460d11b0876f", // Linea rollup / message service
        Asset::Native,
        BridgeProtocol::Linea,
    ),
    bridge(
        "bridge-starkgate",
        "0xae0ee0a63a2ce6baeeffe56e7714fb4efe48d419", // StarkGate ETH bridge
        Asset::Native,
        BridgeProtocol::Starknet,
    ),
    bridge(
        "bridge-ronin",
        "0x64192819ac13ef72bf6b5ae239ac672b43a9af08", // Ronin mainchain gateway
        Asset::Native,
        BridgeProtocol::Ronin,
    ),
    bridge(
        "bridge-zksync",
        "0x32400084c286cf3e17e7b677ea9583e60a000324", // ZKsync Era diamond proxy
        Asset::Native,
        BridgeProtocol::Zksync,
    ),
    bridge(
        "bridge-hop",
        "0xb8901acb165ed027e32754e0ffe830802919727f", // Hop ETH L1 bridge
        Asset::Native,
        BridgeProtocol::Hop,
    ),
    bridge(
        "bridge-synapse",
        "0x6571d6be3d8460cf5f7d6711cd9961860029d85f", // Synapse L1 bridge zap (wraps ether)
        Asset::Native,
        BridgeProtocol::Synapse,
    ),
    bridge(
        "bridge-wormhole-ether",
        "0x3ee18b2214aff97000d974cf647e7c347e8fa585", // Wormhole token bridge
        Asset::Native,
        BridgeProtocol::Wormhole,
    ),
    bridge(
        "bridge-wormhole-token",
        "0x3ee18b2214aff97000d974cf647e7c347e8fa585",
        Asset::Token(USDC),
        BridgeProtocol::Wormhole,
    ),
    // A trace started at a labelled bridge: the first ether deposit into Arbitrum One's
    // delayed inbox, forward from the inbox itself.
    Scenario {
        name: "bridge-start",
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::Into {
            address: "0x4dbd4fc535ac27206064b68ffcf827b0a60bab3f",
            asset: Asset::Native,
            from: ETH_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Bridge(BridgeProtocol::Arbitrum),
    },
    // ---- Arbitrum One ----
    // Ether a source does not list, placed by the balance: ether paid into Uniswap's
    // SwapRouter02, traced from the payer's last listed ether received.
    // Added after the forward query's 40 on Arbitrum One (35 payers with more than 20
    // movements, 2 whose ether was all unlisted, so none to start from): the payment into
    // the router traced back, through the payer's ether (placed pieces are sources).
    Scenario {
        name: "unlisted-ether",
        net: Net::Arbitrum,
        direction: Direction::Backward,
        query: Query::Into {
            address: SWAP_ROUTER02,
            asset: Asset::Native,
            from: ARB_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Unlisted,
    },
    Scenario {
        name: "unlisted-ether",
        net: Net::Arbitrum,
        direction: Direction::Forward,
        query: Query::Into {
            address: SWAP_ROUTER02,
            asset: Asset::Native,
            from: ARB_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Unlisted,
    },
    // A withdrawal to Ethereum: ether paid into ArbSys.
    Scenario {
        name: "withdrawal",
        net: Net::Arbitrum,
        direction: Direction::Forward,
        query: Query::Into {
            address: "0x0000000000000000000000000000000000000064",
            asset: Asset::Native,
            from: ARB_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Withdrawal,
    },
    // ---- OP Mainnet ----
    // Added after the forward query's 40 on Arbitrum One (35 payers with more than 20
    // movements, 2 whose ether was all unlisted, so none to start from): the payment into
    // the router traced back, through the payer's ether (placed pieces are sources).
    Scenario {
        name: "unlisted-ether",
        net: Net::Optimism,
        direction: Direction::Backward,
        query: Query::Into {
            address: SWAP_ROUTER02,
            asset: Asset::Native,
            from: OP_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Unlisted,
    },
    Scenario {
        name: "unlisted-ether",
        net: Net::Optimism,
        direction: Direction::Forward,
        query: Query::Into {
            address: SWAP_ROUTER02,
            asset: Asset::Native,
            from: OP_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Unlisted,
    },
    // Ether brought from Ethereum, traced back: OP Mainnet's portal.
    Scenario {
        name: "brought-from-ethereum",
        net: Net::Optimism,
        direction: Direction::Backward,
        query: Query::PortalSpend {
            portal: "0xbeb5fc579115071764c7423a4f12edde41f106ed",
            from: ETH_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Brought,
    },
    // A withdrawal to Ethereum: ether paid into the L2StandardBridge predeploy.
    Scenario {
        name: "withdrawal",
        net: Net::Optimism,
        direction: Direction::Forward,
        query: Query::Into {
            address: "0x4200000000000000000000000000000000000010",
            asset: Asset::Native,
            from: OP_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Withdrawal,
    },
    // ---- Base ----
    Scenario {
        name: "brought-from-ethereum",
        net: Net::Base,
        direction: Direction::Backward,
        query: Query::PortalSpend {
            portal: "0x49048044d57e1c92a77f79988d21fa8faf74e97e",
            from: ETH_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Brought,
    },
    Scenario {
        name: "withdrawal",
        net: Net::Base,
        direction: Direction::Forward,
        query: Query::Into {
            address: "0x4200000000000000000000000000000000000010",
            asset: Asset::Native,
            from: BASE_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Withdrawal,
    },
    // ---- Tron ----
    // A SunSwap swap: USDT paid into SunSwap's labelled smart router.
    Scenario {
        name: "sunswap",
        net: Net::Tron,
        direction: Direction::Forward,
        query: Query::Into {
            address: "TFVisXFaijZfeyeSjCEVkHfex7HGdTxzF9",
            asset: Asset::Token(USDT_TRON),
            from: TRON_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Swap,
    },
    // The same through a pool without a label: USDT paid into SunSwap V1's USDT exchange.
    Scenario {
        name: "sunswap-v1",
        net: Net::Tron,
        direction: Direction::Forward,
        query: Query::Into {
            address: "TQn9Y2khEsLJW1ChVWFMSMeRDow5KcbLSE",
            asset: Asset::Token(USDT_TRON),
            from: TRON_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Swap,
    },
    Scenario {
        name: "exchange-label",
        net: Net::Tron,
        direction: Direction::Backward,
        query: Query::OutOf {
            address: BINANCE_TRON,
            asset: Asset::Token(USDT_TRON),
            from: TRON_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::ExchangeLabel,
    },
    Scenario {
        name: "deposit",
        net: Net::Tron,
        direction: Direction::Forward,
        query: Query::Into {
            address: BINANCE_TRON,
            asset: Asset::Token(USDT_TRON),
            from: TRON_FROM,
        },
        seed: SeedRule::SenderBefore2,
        path: PathCheck::Deposit { gas: true },
    },
    // A busy wallet without a label: USDT the first payer of Binance's labelled Tron wallet
    // from 2024-06-01 (TDqSqu…hSCf, busy, no label) paid out, traced back to it.
    Scenario {
        name: "busy-wallet",
        net: Net::Tron,
        direction: Direction::Backward,
        query: Query::OutOf {
            address: "TDqSquXBgUCLYvYC4XZgrprLK589dkhSCf",
            asset: Asset::Token(USDT_TRON),
            from: TRON_FROM,
        },
        seed: SeedRule::Found,
        path: PathCheck::Busy,
    },
];

const fn bridge(
    name: &'static str,
    address: &'static str,
    asset: Asset,
    protocol: BridgeProtocol,
) -> Scenario {
    Scenario {
        name,
        net: Net::Ethereum,
        direction: Direction::Forward,
        query: Query::Into {
            address,
            asset,
            from: ETH_FROM,
        },
        seed: SeedRule::SenderBefore,
        path: PathCheck::Bridge(protocol),
    }
}

/// A transfer a query found.
#[derive(Debug, Clone)]
struct Found {
    tx: String,
    block: u64,
    /// Tron: the block's time in milliseconds.
    time_ms: u64,
    from: Address,
    to: Address,
    token: Option<Address>,
}

/// Whether the report and recording reach the scenario's path; `Err` says what it reached
/// instead.
fn reaches(
    path: PathCheck,
    seed: &AccountSeed,
    report: &AccountTraceReport,
    rec: &AccountRecording,
) -> Result<(), String> {
    let leads = &report.leads;
    let has = |f: &dyn Fn(&ct_trace::account::AccountLead) -> bool| leads.iter().any(f);
    let ok = match path {
        PathCheck::Swap => report.stats.swaps > 0,
        PathCheck::SwapVia(c) => report.flows.iter().any(|f| {
            f.swap
                .as_ref()
                .is_some_and(|s| s.contract.as_str().eq_ignore_ascii_case(c))
        }),
        PathCheck::ExchangeLabel => has(&|l| {
            l.category == Some(EntityCategory::Exchange)
                && matches!(l.claim, ct_core::Claim::Attribution { .. })
        }),
        PathCheck::Deposit { gas } => has(&|l| match &l.claim {
            ct_core::Claim::Inference {
                heuristic,
                evidence,
                ..
            } => {
                heuristic == "account.deposit_address"
                    && (!gas || evidence.iter().any(|e| e.contains("(for fees) came from")))
            }
            _ => false,
        }),
        PathCheck::Busy => has(&|l| l.title == "Likely service (busy wallet)"),
        PathCheck::Contract => has(&|l| l.title.starts_with("Sent to a contract")),
        PathCheck::Safe => {
            let safe = rec.accounts.get(seed.to.as_str()).is_some_and(|a| {
                a.code_hash.as_deref().is_some_and(|h| {
                    ct_heuristics::account::SAFE_PROXY_CODE_HASHES
                        .contains(&h.to_ascii_lowercase().as_str())
                })
            });
            safe && !has(&|l| {
                l.address.as_ref() == Some(&seed.to) && l.title.starts_with("Sent to a contract")
            })
        }
        PathCheck::Bridge(p) => has(&|l| {
            l.bridge_exits.iter().any(|x| match &x.outcome {
                ct_trace::account::BridgeOutcome::Recorded { deposit, .. } => {
                    family(deposit.protocol) == family(p)
                }
                _ => false,
            })
        }),
        PathCheck::Withdrawal => has(&|l| {
            l.bridge_exits.iter().any(|x| match &x.outcome {
                ct_trace::account::BridgeOutcome::Recorded { deposit, .. } => {
                    deposit.withdrawal.is_some()
                }
                _ => false,
            })
        }),
        PathCheck::Unlisted => report.stats.unlisted_placed > 0,
        PathCheck::Brought => has(&|l| l.title.starts_with("Brought from Ethereum")),
    };
    if ok {
        return Ok(());
    }
    let mut leads: Vec<String> = leads
        .iter()
        .filter(|l| !matches!(l.kind, LeadKind::Unexplored { .. }) || l.amount > 0)
        .map(|l| l.title.clone())
        .collect();
    leads.sort();
    leads.dedup();
    leads.truncate(6);
    Err(format!(
        "did not reach the scenario's path ({path:?}); swaps {}, leads: {}",
        report.stats.swaps,
        leads.join("; ")
    ))
}

/// Record families: a protocol and its variants.
fn family(p: BridgeProtocol) -> String {
    let s = format!("{p:?}");
    match s.as_str() {
        "Hop" | "HopCctp" => "hop".into(),
        "Synapse" | "SynapseAndSwap" => "synapse".into(),
        x if x.starts_with("Wormhole") => "wormhole".into(),
        _ => s,
    }
}

/// The sources a set's facts are checked against, as the gate's tests build them.
pub fn sources(net: Net) -> Result<Vec<Box<dyn FactSource>>, String> {
    use ct_verify::account::eth::EthRpc;
    match net {
        Net::Tron => {
            let keys = ct_providers::HostKeys::default();
            ct_providers::set_tron_keys(
                &keys,
                env_key("CT_TRONGRID_KEY"),
                env_key("CT_TRONSCAN_KEY"),
            );
            let http = ct_providers::http_client_with_keys(keys).map_err(|e| e.to_string())?;
            Ok(vec![
                Box::new(ct_verify::account::tron::TronNode::trongrid(http.clone())),
                Box::new(ct_verify::account::tron::Tronscan::mainnet(http)),
            ])
        }
        Net::Ethereum => {
            let http = ct_providers::default_http_client().map_err(|e| e.to_string())?;
            let infura = env_key("CT_INFURA_KEY").ok_or("set CT_INFURA_KEY")?;
            let key = env_key("CT_ALCHEMY_KEY").ok_or("set CT_ALCHEMY_KEY")?;
            Ok(vec![
                Box::new(EthRpc::infura(infura, http.clone()).with_names(Arc::new(http.clone()))),
                Box::new(EthRpc::alchemy(key, http.clone())),
                Box::new(EthRpc::publicnode(http)),
            ])
        }
        _ => {
            let http = ct_providers::default_http_client().map_err(|e| e.to_string())?;
            let infura = env_key("CT_INFURA_KEY").ok_or("set CT_INFURA_KEY")?;
            let node = EthRpc::infura_on(net.chain(), infura, http.clone())
                .ok_or("no Infura node for the chain")?;
            Ok(vec![Box::new(node.with_names(Arc::new(http)))])
        }
    }
}

impl Sampler {
    /// One account scenario set: each scenario's candidates in its query's order, until one
    /// is admitted or [`MAX_CANDIDATES`] were considered.
    pub async fn account_scenarios(mut self, net: Net) -> Result<(), String> {
        self.manifest.window = net.window();
        let chain = net.chain();
        let live: Box<dyn AccountProvider> = match net {
            Net::Tron => {
                let keys = ct_providers::HostKeys::default();
                ct_providers::set_tron_keys(
                    &keys,
                    env_key("CT_TRONGRID_KEY"),
                    env_key("CT_TRONSCAN_KEY"),
                );
                let http = ct_providers::http_client_with_keys(keys).map_err(|e| e.to_string())?;
                Box::new(
                    ct_providers::FallbackAccount::new(vec![
                        Box::new(
                            ct_providers::TronGrid::mainnet(http.clone())
                                .with_tronscan_heights(
                                    "apilist.tronscanapi.com",
                                    "https://apilist.tronscanapi.com",
                                )
                                .with_page_rows(PAGE_ROWS),
                        ),
                        Box::new(ct_providers::Tronscan::mainnet(http.clone())),
                    ])
                    .with_account_order(&[1, 0]),
                )
            }
            _ => {
                let key = env_key("CT_ALCHEMY_KEY").ok_or("set CT_ALCHEMY_KEY")?;
                let http = ct_providers::default_http_client().map_err(|e| e.to_string())?;
                Box::new(
                    ct_providers::evm_provider(chain, http, Arc::new(move || Some(key.clone())))
                        .ok_or("no reader for the chain")?
                        .with_page_rows(PAGE_ROWS),
                )
            }
        };
        let sources_owned = sources(net)?;
        let sources: Vec<&dyn FactSource> = sources_owned.iter().map(|s| s.as_ref()).collect();
        let labels = ct_labels::LabelIndex::with_builtin().map_err(|e| e.to_string())?;
        for sc in SCENARIOS.iter().filter(|s| s.net == net) {
            let dir = dir_name(sc.direction);
            if self.admitted_in(sc.name, dir) > 0 {
                continue;
            }
            let considered = self
                .manifest
                .candidates
                .iter()
                .filter(|c| c.stratum == sc.name && c.direction == dir)
                .count();
            if considered >= MAX_CANDIDATES {
                continue;
            }
            eprintln!("== {} {dir}", sc.name);
            let found = self.find(net, sc.query).await?;
            for f in found.into_iter().take(MAX_CANDIDATES) {
                if self.decided(&f.tx, sc.name, dir) {
                    continue;
                }
                eprintln!("{} {dir} {}", sc.name, f.tx);
                let as_of = f.block + net.window();
                let outcome = match self.seed_of(net, sc.seed, &f).await {
                    Ok(Some(seed))
                        if !matches!(sc.seed, SeedRule::Found)
                            && self.busy_start(net, &seed, as_of).await? =>
                    {
                        Ok(Outcome::Excluded(format!(
                            "the start address has more than {ACCOUNT_HISTORY} movements (counted from the transfer lists before tracing): nothing is followed"
                        )))
                    }
                    Ok(Some(seed)) => {
                        scenario_candidate(live.as_ref(), &labels, &sources, net, sc, f.block, seed)
                            .await
                    }
                    Ok(None) => Ok(Outcome::Excluded(
                        "no earlier transfer of the asset into the sender to start from".into(),
                    )),
                    Err(e) => Ok(Outcome::Excluded(format!("the seed's query failed: {e}"))),
                };
                let pick = Pick {
                    stratum: sc.name,
                    direction: sc.direction,
                    tx: f.tx.clone(),
                    vout: None,
                    to: None,
                    token: None,
                };
                let admitted = matches!(outcome, Ok(Outcome::Admitted(..)));
                if self.decide(f.block, &pick, outcome) {
                    return Err("a wrong fact or a replay difference: see the manifest".into());
                }
                let blocks = self.manifest.candidates.iter().map(|c| c.block);
                self.manifest.heights =
                    [blocks.clone().min().unwrap_or(0), blocks.max().unwrap_or(0)];
                short::save_manifest(&self.manifest);
                if admitted {
                    break;
                }
            }
        }
        self.summary();
        Ok(())
    }

    // ---- the queries ----

    async fn find(&self, net: Net, q: Query) -> Result<Vec<Found>, String> {
        match (net, q) {
            (
                Net::Tron,
                Query::Into {
                    address,
                    asset,
                    from,
                },
            ) => self.tron_list(address, asset, from, true).await,
            (
                Net::Tron,
                Query::OutOf {
                    address,
                    asset,
                    from,
                },
            ) => self.tron_list(address, asset, from, false).await,
            (Net::Tron, _) => Err("not a Tron query".into()),
            (
                _,
                Query::Into {
                    address,
                    asset,
                    from,
                },
            ) => {
                let p = transfers_params(
                    net,
                    matches!(asset, Asset::ContractEther),
                    asset.token(),
                    from,
                    None,
                    "asc",
                    MAX_CANDIDATES * 3,
                )
                .with("toAddress", address);
                self.asset_transfers(net, p).await
            }
            (
                _,
                Query::OutOf {
                    address,
                    asset,
                    from,
                },
            ) => {
                let p = transfers_params(
                    net,
                    matches!(asset, Asset::ContractEther),
                    asset.token(),
                    from,
                    None,
                    "asc",
                    MAX_CANDIDATES * 3,
                )
                .with("fromAddress", address);
                self.asset_transfers(net, p).await
            }
            (_, Query::PortalSpend { portal, from }) => self.portal_spends(net, portal, from).await,
            (_, Query::SafeProxies { factory, from }) => self.safe_proxies(factory, from).await,
        }
    }

    fn alchemy(&self, net: Net) -> Result<String, String> {
        let key = env_key("CT_ALCHEMY_KEY").ok_or("set CT_ALCHEMY_KEY")?;
        let n = ct_providers::Network::of(net.chain()).ok_or("not an EVM chain")?;
        Ok(format!("{}/{key}", n.alchemy_url()))
    }

    /// `alchemy_getAssetTransfers`, one page: each transaction once (its first transfer as
    /// listed).
    async fn asset_transfers(&self, net: Net, params: Value) -> Result<Vec<Found>, String> {
        // Paced: Alchemy answered HTTP 429 to these lists asked back to back (2026-12-11).
        tokio::time::sleep(Duration::from_millis(400)).await;
        let url = self.alchemy(net)?;
        let r = self
            .rpc(&url, "alchemy_getAssetTransfers", json!([params]))
            .await?;
        let chain = net.chain();
        let mut out: Vec<Found> = Vec::new();
        for t in r["transfers"].as_array().into_iter().flatten() {
            let tx = t["hash"].as_str().unwrap_or_default().to_string();
            if tx.is_empty() || out.iter().any(|f| f.tx == tx) {
                continue;
            }
            let (Some(from), Some(to), Some(block)) = (
                t["from"].as_str(),
                t["to"].as_str(),
                hex_u64(&t["blockNum"]),
            ) else {
                continue;
            };
            let token = match t["category"].as_str() {
                Some("external" | "internal") => None,
                _ => t["rawContract"]["address"]
                    .as_str()
                    .and_then(|a| Address::parse(chain, a).ok()),
            };
            let (Ok(from), Ok(to)) = (Address::parse(chain, from), Address::parse(chain, to))
            else {
                continue;
            };
            out.push(Found {
                tx,
                block,
                time_ms: 0,
                from,
                to,
                token,
            });
        }
        Ok(out)
    }

    /// TronGrid's TRC-20 list of an address, oldest first from `from_ms` (into it or out of
    /// it).
    async fn tron_list(
        &self,
        address: &str,
        asset: Asset,
        from_ms: u64,
        into: bool,
    ) -> Result<Vec<Found>, String> {
        let Asset::Token(token) = asset else {
            return Err("Tron scenarios are about USDT".into());
        };
        let side = if into { "only_to" } else { "only_from" };
        let url = format!(
            "https://api.trongrid.io/v1/accounts/{address}/transactions/trc20?{side}=true&contract_address={token}&min_timestamp={from_ms}&order_by=block_timestamp,asc&limit={}",
            MAX_CANDIDATES * 3
        );
        let v = self.tron_get(&url).await?;
        let mut out = Vec::new();
        for t in v["data"].as_array().into_iter().flatten() {
            let tx = t["transaction_id"].as_str().unwrap_or_default().to_string();
            if out.iter().any(|f: &Found| f.tx == tx) {
                continue;
            }
            let (Some(from), Some(to), Some(ms)) = (
                t["from"].as_str(),
                t["to"].as_str(),
                t["block_timestamp"].as_u64(),
            ) else {
                continue;
            };
            let block = self.tron_block_of(&tx).await?;
            out.push(Found {
                tx,
                block,
                time_ms: ms,
                from: Address::parse(Chain::Tron, from).map_err(|e| e.to_string())?,
                to: Address::parse(Chain::Tron, to).map_err(|e| e.to_string())?,
                token: Some(Address::parse(Chain::Tron, token).map_err(|e| e.to_string())?),
            });
            if out.len() >= MAX_CANDIDATES {
                break;
            }
        }
        Ok(out)
    }

    async fn tron_block_of(&self, tx: &str) -> Result<u64, String> {
        let info = self
            .tron_post(
                "https://api.trongrid.io/walletsolidity/gettransactioninfobyid",
                json!({ "value": tx }),
            )
            .await?;
        info["blockNumber"]
            .as_u64()
            .ok_or_else(|| format!("{tx}: no block"))
    }

    async fn tron_get(&self, url: &str) -> Result<Value, String> {
        // Without a key TronGrid answered HTTP 429 at one list every 0.5 s (2026-12-11).
        let pace = if env_key("CT_TRONGRID_KEY").is_some() {
            500
        } else {
            1_500
        };
        for attempt in 0..4 {
            tokio::time::sleep(Duration::from_millis(pace)).await;
            let mut req = self.web.get(url);
            if let Some(k) = env_key("CT_TRONGRID_KEY") {
                req = req.header("TRON-PRO-API-KEY", k);
            }
            match req.send().await {
                Ok(r) if r.status().is_success() => {
                    return r.json().await.map_err(|e| e.without_url().to_string());
                }
                Ok(r) if attempt < 3 && r.status().as_u16() == 429 => {
                    eprintln!("  TronGrid: HTTP 429, again in 35 s");
                    tokio::time::sleep(Duration::from_secs(35)).await;
                    continue;
                }
                Ok(r) if attempt < 3 => eprintln!("  TronGrid: HTTP {}, again", r.status()),
                Ok(r) => return Err(format!("TronGrid: HTTP {}", r.status())),
                Err(e) if attempt < 3 => eprintln!("  TronGrid: {}, again", e.without_url()),
                Err(e) => return Err(format!("TronGrid: {}", e.without_url())),
            }
            tokio::time::sleep(Duration::from_secs(2 << attempt)).await;
        }
        unreachable!()
    }

    /// Ether paid into an OP Stack portal on Ethereum; for each payer, its first ether
    /// transfer on the rollup from the rollup block of the payment's time.
    async fn portal_spends(&self, net: Net, portal: &str, from: u64) -> Result<Vec<Found>, String> {
        let p = transfers_params(
            Net::Ethereum,
            false,
            None,
            from,
            None,
            "asc",
            MAX_CANDIDATES,
        )
        .with("toAddress", portal);
        let deposits = self.asset_transfers(Net::Ethereum, p).await?;
        let l1 = self.alchemy(Net::Ethereum)?;
        let l2 = self.alchemy(net)?;
        let latest = self
            .rpc(&l2, "eth_getBlockByNumber", json!(["latest", false]))
            .await?;
        let (Some(latest_n), Some(latest_t)) =
            (hex_u64(&latest["number"]), hex_u64(&latest["timestamp"]))
        else {
            return Err("the rollup's latest block".into());
        };
        let mut out = Vec::new();
        for d in deposits {
            let b = self
                .rpc(
                    &l1,
                    "eth_getBlockByNumber",
                    json!([format!("0x{:x}", d.block), false]),
                )
                .await?;
            let t = hex_u64(&b["timestamp"]).ok_or("an Ethereum block's time")?;
            let start = latest_n.saturating_sub(latest_t.saturating_sub(t) / 2);
            let p = transfers_params(net, false, None, start, None, "asc", 1)
                .with("fromAddress", d.from.as_str());
            if let Some(spend) = self.asset_transfers(net, p).await?.into_iter().next() {
                out.push(spend);
            }
        }
        Ok(out)
    }

    /// Safe proxies made by `factory` in 2,000 blocks from `from` (its `ProxyCreation` logs,
    /// read from Infura), and for each the first transfer into it from its creation on.
    async fn safe_proxies(&self, factory: &str, from: u64) -> Result<Vec<Found>, String> {
        const PROXY_CREATION: &str =
            "0x4f51faf6c4561ff95f067657e43439f0f856d97c04d9ec9070a6199ad418e235";
        let infura = env_key("CT_INFURA_KEY").ok_or("set CT_INFURA_KEY")?;
        let url = format!("https://mainnet.infura.io/v3/{infura}");
        let logs = self
            .rpc(
                &url,
                "eth_getLogs",
                json!([{
                    "address": factory,
                    "topics": [PROXY_CREATION],
                    "fromBlock": format!("0x{from:x}"),
                    "toBlock": format!("0x{:x}", from + 1_999),
                }]),
            )
            .await?;
        let mut out = Vec::new();
        for l in logs.as_array().into_iter().flatten() {
            let data = l["data"].as_str().unwrap_or_default();
            let Some(block) = hex_u64(&l["blockNumber"]) else {
                continue;
            };
            if data.len() < 66 {
                continue;
            }
            let proxy = format!("0x{}", &data[26..66]);
            let p = json!({
                "fromBlock": format!("0x{block:x}"),
                "toAddress": proxy,
                "category": ["external", "internal", "erc20"],
                "order": "asc",
                "maxCount": "0x1",
                "excludeZeroValue": true,
                "withMetadata": false,
            });
            if let Some(f) = self
                .asset_transfers(Net::Ethereum, p)
                .await?
                .into_iter()
                .next()
            {
                out.push(f);
            }
            if out.len() >= MAX_CANDIDATES {
                break;
            }
        }
        Ok(out)
    }

    /// Whether the seed address has more movements of the seed asset up to `as_of` than a
    /// trace reads ([`ACCOUNT_HISTORY`]), counted from the transfer lists, which list no more
    /// than its history does: forward, the trace would stop at the start ("more than N
    /// movements: nothing is followed", A.5), so the candidate is left out with that reason
    /// without tracing it. Ether: every transaction the address sent (each paid a fee, whatever
    /// it moved) and the ether it received; a token: its transfers in and out.
    async fn busy_start(&self, net: Net, seed: &AccountSeed, as_of: u64) -> Result<bool, String> {
        let limit = ACCOUNT_HISTORY as usize + 1;
        let u = seed.to.as_str();
        let token = seed.token.as_ref().map(|t| t.to_string());
        if net == Net::Tron {
            let Some(token) = token else {
                return Ok(false);
            };
            // Tron blocks are 3 s apart: the as-of block's time from the seed's.
            let tx = self.tron_block_of(&seed.tx_hash).await?;
            let ms = self.tron_block_time(tx).await? + (as_of - tx) * 3_000;
            let url = format!(
                "https://api.trongrid.io/v1/accounts/{u}/transactions/trc20?contract_address={token}&max_timestamp={ms}&order_by=block_timestamp,asc&limit={limit}"
            );
            let v = self.tron_get(&url).await?;
            return Ok(v["data"].as_array().map_or(0, |d| d.len()) >= limit);
        }
        let count = |mut p: Value| {
            p["toBlock"] = json!(format!("0x{as_of:x}"));
            p["maxCount"] = json!(format!("0x{limit:x}"));
            p
        };
        let mut n = 0;
        let (sent, received) = match &token {
            None => {
                let mut sent = transfers_params(net, false, None, 0, None, "asc", limit)
                    .with("fromAddress", u);
                sent["excludeZeroValue"] = json!(false);
                (
                    sent,
                    transfers_params(net, true, None, 0, None, "asc", limit).with("toAddress", u),
                )
            }
            Some(t) => (
                transfers_params(net, false, Some(t), 0, None, "asc", limit).with("fromAddress", u),
                transfers_params(net, false, Some(t), 0, None, "asc", limit).with("toAddress", u),
            ),
        };
        for p in [sent, received] {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let url = self.alchemy(net)?;
            let r = self
                .rpc(&url, "alchemy_getAssetTransfers", json!([count(p)]))
                .await?;
            n += r["transfers"].as_array().map_or(0, |t| {
                t.iter()
                    .filter(|x| {
                        !(x["from"]
                            .as_str()
                            .is_some_and(|a| a.eq_ignore_ascii_case(u))
                            && x["to"].as_str().is_some_and(|a| a.eq_ignore_ascii_case(u)))
                    })
                    .count()
            });
        }
        Ok(n >= limit)
    }

    async fn tron_block_time(&self, block: u64) -> Result<u64, String> {
        let b = self
            .tron_post(
                "https://api.trongrid.io/wallet/getblockbynum",
                json!({ "num": block }),
            )
            .await?;
        b["block_header"]["raw_data"]["timestamp"]
            .as_u64()
            .ok_or_else(|| format!("block {block}: no time"))
    }

    /// The seed a found transfer gives under the rule; `None` when there is nothing earlier
    /// to start from.
    async fn seed_of(
        &self,
        net: Net,
        rule: SeedRule,
        f: &Found,
    ) -> Result<Option<AccountSeed>, String> {
        if let SeedRule::SenderBefore2 = rule {
            let Some(first) = self.earlier(net, &f.from, f.token.as_ref(), f).await? else {
                return Ok(None);
            };
            let Some(second) = self
                .earlier(net, &first.from, first.token.as_ref(), &first)
                .await?
            else {
                return Ok(None);
            };
            return Ok(Some(AccountSeed {
                tx_hash: second.tx,
                to: first.from,
                token: second.token,
            }));
        }
        let (u, token) = match rule {
            SeedRule::SenderBefore2 => unreachable!(),
            SeedRule::Found => {
                return Ok(Some(AccountSeed {
                    tx_hash: f.tx.clone(),
                    to: f.to.clone(),
                    token: f.token.clone(),
                }));
            }
            SeedRule::SenderBefore => (&f.from, f.token.as_ref().map(|t| t.to_string())),
            SeedRule::RecipientBefore(t) => (&f.to, Some(t.to_string())),
        };
        let token = token.and_then(|t| Address::parse(net.chain(), &t).ok());
        Ok(self
            .earlier(net, u, token.as_ref(), f)
            .await?
            .map(|e| AccountSeed {
                tx_hash: e.tx,
                to: u.clone(),
                token: e.token,
            }))
    }

    /// The latest transfer of `token` (none: the native coin) into `u` from another address,
    /// in a block before `f`'s (on Tron, at an earlier time).
    async fn earlier(
        &self,
        net: Net,
        u: &Address,
        token: Option<&Address>,
        f: &Found,
    ) -> Result<Option<Found>, String> {
        if net == Net::Tron {
            let Some(token) = token else {
                return Err("Tron scenarios are about USDT".into());
            };
            let url = format!(
                "https://api.trongrid.io/v1/accounts/{u}/transactions/trc20?only_to=true&contract_address={token}&max_timestamp={}&order_by=block_timestamp,desc&limit=10",
                f.time_ms.saturating_sub(1)
            );
            let v = self.tron_get(&url).await?;
            for t in v["data"].as_array().into_iter().flatten() {
                let (Some(tx), Some(from), Some(ms)) = (
                    t["transaction_id"].as_str(),
                    t["from"].as_str(),
                    t["block_timestamp"].as_u64(),
                ) else {
                    continue;
                };
                if from == u.as_str() || t["value"].as_str() == Some("0") {
                    continue;
                }
                return Ok(Some(Found {
                    tx: tx.to_string(),
                    block: self.tron_block_of(tx).await?,
                    time_ms: ms,
                    from: Address::parse(Chain::Tron, from).map_err(|e| e.to_string())?,
                    to: u.clone(),
                    token: Some(token.clone()),
                }));
            }
            return Ok(None);
        }
        let token = token.map(|t| t.to_string());
        let p = transfers_params(
            net,
            true,
            token.as_deref(),
            0,
            Some(f.block.saturating_sub(1)),
            "desc",
            10,
        )
        .with("toAddress", u.as_str());
        Ok(self
            .asset_transfers(net, p)
            .await?
            .into_iter()
            .find(|t| t.from != *u))
    }
}

/// `alchemy_getAssetTransfers` parameters for an asset from a block (to a block), in an
/// order. Ether is the transactions' own value (`external`); with `internal`, on Ethereum
/// also what contracts paid (which Alchemy lists only there): a scenario's query takes ether
/// paid by its sender's own transaction, the transfer a seed starts from any ether received.
fn transfers_params(
    net: Net,
    internal: bool,
    token: Option<&str>,
    from: u64,
    to: Option<u64>,
    order: &str,
    count: usize,
) -> Value {
    let mut p = json!({
        "fromBlock": format!("0x{from:x}"),
        "order": order,
        "maxCount": format!("0x{count:x}"),
        "excludeZeroValue": true,
        "withMetadata": false,
    });
    if let Some(to) = to {
        p["toBlock"] = json!(format!("0x{to:x}"));
    }
    match token {
        None if internal && net == Net::Ethereum => p["category"] = json!(["external", "internal"]),
        None => p["category"] = json!(["external"]),
        Some(t) => {
            p["category"] = json!(["erc20"]);
            p["contractAddresses"] = json!([t]);
        }
    }
    p
}

trait With {
    fn with(self, k: &str, v: &str) -> Self;
}

impl With for Value {
    fn with(mut self, k: &str, v: &str) -> Value {
        self[k] = json!(v);
        self
    }
}

/// Record a scenario's trace live with labels and address checks on (the app's defaults)
/// and the short settings, check that it reaches the path, then admit it by A.5's rules.
async fn scenario_candidate(
    live: &dyn AccountProvider,
    labels: &dyn ct_core::LabelLookup,
    sources: &[&dyn FactSource],
    net: Net,
    sc: &Scenario,
    block: u64,
    seed: AccountSeed,
) -> Result<Outcome, String> {
    let as_of = block + net.window();
    let config = AccountTraceConfig {
        direction: sc.direction,
        max_hops: HOPS,
        max_addresses: ACCOUNT_ADDRESSES,
        max_history: ACCOUNT_HISTORY,
        rule: AllocationRule::ProRata,
        check_addresses: true,
        as_of_height: Some(as_of),
        ..Default::default()
    };
    let up_to = UpTo::new(live, as_of);
    let rec = AccountRecorder::new(&up_to);
    let recorded_labels = rec.labels(labels);
    let report = match trace_account(
        &rec,
        &recorded_labels,
        seed.clone(),
        config.clone(),
        &mut |_| {},
    )
    .await
    {
        Ok(r) => r,
        Err(e) => return Ok(Outcome::Excluded(format!("the trace failed: {e}"))),
    };
    let mut recording = rec.into_recording();
    recording.tip_height = Some(as_of);
    recording.history_source = Some(up_to.history_source());
    recording.tx_source = Some(up_to.name().to_string());
    let trace = Trace::Account {
        seed,
        config,
        recording,
        report,
    };
    if let Some(reason) = pre_admit(&trace).await? {
        return Ok(Outcome::Excluded(reason));
    }
    let Trace::Account {
        seed,
        recording,
        report,
        ..
    } = &trace
    else {
        unreachable!()
    };
    if let Err(why) = reaches(sc.path, seed, report, recording) {
        return Ok(Outcome::Excluded(why));
    }
    let per_tx = if net == Net::Tron {
        TRON_SECS_PER_TX
    } else {
        ETH_SECS_PER_TX
    };
    let n = transactions_to_check(recording);
    if n as f64 * per_tx > ACCOUNT_CHECK_SECS as f64 {
        return Ok(Outcome::Excluded(format!(
            "{n} transactions to check: about {:.0} s, over the {ACCOUNT_CHECK_SECS} s budget",
            n as f64 * per_tx
        )));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (v, secs) = timed(
        ACCOUNT_CHECK_SECS,
        stop.clone(),
        ct_verify::account::verify_account_recording_stoppable(
            recording,
            sources,
            now_secs(),
            &mut |_| {},
            &stop,
        ),
    )
    .await;
    match admit(&v, stop.load(Ordering::SeqCst), ACCOUNT_CHECK_SECS)
        .map_err(|e| quarantine(&trace, e))?
    {
        Some(reason) => Ok(Outcome::Excluded(reason)),
        None => Ok(Outcome::Admitted(Box::new(trace), secs)),
    }
}
