// The UI contract. Mirrors crates/ct-service/src/views.rs and the serde shapes of
// ct-core / ct-trace types exactly. Bitcoin amounts are base units (sats) as numbers;
// Ethereum and Tron amounts are base units as decimal strings (`Units`). Times are Unix
// seconds. Change this file only together with the Rust side.

export type Chain = "bitcoin" | "ethereum" | "tron" | "arbitrum" | "optimism" | "base";
export type Confidence = "low" | "medium" | "high" | "certain";
export type Direction = "forward" | "backward";
export type EntityCategory =
  | "exchange"
  /** A token's issuer (e.g. the USDT contract owner, where redeemed tokens end). */
  | "token_issuer"
  | "mixer"
  | "bridge"
  | "dex"
  | "defi"
  | "swap_service"
  | "payment_processor"
  | "wallet_service"
  | "mining_pool"
  | "gambling"
  | "darknet"
  | "scam"
  | "ransomware"
  | "hack"
  | "terrorist_financing"
  | "sanctioned"
  | "individual"
  | "unknown_service";

/** A validated address as serialised by ct-core. */
export interface Address {
  chain: Chain;
  value: string;
}

/** How we know something (ADR-0005). Never show an inference or attribution as a fact. */
export type Claim =
  | { kind: "fact" }
  | { kind: "inference"; heuristic: string; confidence: Confidence; evidence: string[] }
  | {
      kind: "attribution";
      source: string;
      confidence: Confidence;
      as_of: string | null;
      url?: string;
    };

export interface BlockRef {
  height: number;
  hash: string;
  time: number;
}

/** Errors come back with a kind (for styling) and a plain-language message. */
export interface ServiceError {
  /** `conflict`: changed in another window since it was opened; nothing was written.
   * `key_required`: the chain's source needs an API key not saved yet (Ethereum: a free
   * Alchemy key, in Settings). */
  kind: "invalid_input" | "not_found" | "unavailable" | "cancelled" | "conflict" | "key_required" | "internal";
  message: string;
}

// ---- status / resolve -----------------------------------------------------------------

export interface SourceView {
  chain: Chain;
  name: string;
}

export interface StatusView {
  version: string;
  /** The Bitcoin data source. */
  provider: string;
  /** The data source of each account chain served (Ethereum, Tron). */
  account_sources?: SourceView[];
  cache: string | null;
  labelled_addresses: number;
  packs: number;
  user_labels_dir: string | null;
  /** Problems found at startup that the app worked around (damaged cache or label file). */
  warnings?: string[];
}

export type ResolveView =
  | { kind: "address"; chain: Chain; address: string; supported: boolean }
  | { kind: "transaction"; txid: string; chain: Chain };

// ---- labels ---------------------------------------------------------------------------

export interface LabelView {
  entity: string;
  category: EntityCategory;
  /** Human-readable category, e.g. "swap service". */
  category_name: string;
  confidence: Confidence;
  pack: string;
  /** Where the label can be checked (URL or reference). */
  source: string;
  as_of: string | null;
  note: string | null;
}

export interface PackView {
  id: string;
  title: string;
  source: string;
  licence: string;
  as_of: string | null;
  labels: number;
  origin: string;
  category: EntityCategory;
  confidence: Confidence;
  /** SHA3-256 of the pack file (absent from older services). */
  digest?: string;
}

export interface AddLabelRequest {
  address: string;
  entity: string;
  category: EntityCategory;
  confidence: Exclude<Confidence, "certain">;
  note?: string | null;
  source?: string | null;
}

export interface OfacUpdateView {
  as_of: string | null;
  addresses: number;
  entries: number;
  unsupported: Record<string, number>;
  reassigned: string[];
  invalid: string[];
  path: string;
}

// ---- address --------------------------------------------------------------------------

export interface AddressSummary {
  address: Address;
  tx_count: number;
  received_outputs: number;
  received: number;
  spent_outputs: number;
  spent: number;
  unconfirmed_tx_count: number;
  unconfirmed_delta: number;
}

export interface TxBrief {
  txid: string;
  height: number | null;
  time: number | null;
  /** Net change for the address, sats (negative = sent). */
  net: number;
  fee: number;
  inputs: number;
  outputs: number;
}

export interface AddressView {
  address: string;
  chain: Chain;
  summary: AddressSummary;
  balance: number;
  labels: LabelView[];
  transactions: TxBrief[];
  more: boolean;
}

// ---- transaction ----------------------------------------------------------------------

export interface ShapeView {
  kind: "simple" | "coinbase" | "coinjoin" | "whirlpool_tx0" | "consolidation" | "batch_payout";
  description: string;
  service_confidence: Confidence | null;
  coinjoin_confidence: Confidence | null;
  evidence: string[];
}

export interface ChangeView {
  output: number;
  confidence: Confidence;
  evidence: string[];
}

export interface InputView {
  address: string | null;
  value: number;
  script_type: string | null;
  prev_txid: string | null;
  prev_vout: number;
  coinbase: boolean;
  label: LabelView | null;
}

export interface OutputView {
  index: number;
  address: string | null;
  value: number;
  script_type: string;
  label: LabelView | null;
  spendable: boolean;
  spent: boolean;
  spent_by: string | null;
  spent_height: number | null;
}

export interface TxView {
  txid: string;
  block: BlockRef | null;
  fee: number;
  vsize: number;
  total_in: number;
  total_out: number;
  shape: ShapeView;
  change: ChangeView | null;
  peel: boolean;
  inputs: InputView[];
  outputs: OutputView[];
}

// ---- trace ----------------------------------------------------------------------------

export interface TraceRequest {
  txid: string;
  vout?: number | null;
  to?: string | null;
  direction: Direction;
  max_hops?: number | null;
  max_txs?: number | null;
  min_sats?: number | null;
  check_addresses?: boolean | null;
  /** Continue an earlier trace: follow only this many sats of the seed (its share). */
  share_sats?: number | null;
  /** Continue an earlier trace whose funds were mixed in this transaction. */
  mixed_in?: string | null;
  /** Continue an earlier trace: that trace's seed, recorded in the settings. */
  continued_from?: string | null;
  /** Trace as the chain stood at this block (a saved trace re-run at its recorded tip). */
  as_of_height?: number | null;
}

export type StopReason =
  | { reason: "hop_limit" }
  | { reason: "budget" }
  | { reason: "error"; detail: string }
  | { reason: "stopped" }
  /** Ether moved that the data source does not list (Arbitrum One, OP Mainnet; ADR-0026). */
  | { reason: "unlisted"; detail: string };

export type LeadKind =
  | { kind: "endpoint" }
  | { kind: "at_rest" }
  | { kind: "mined" }
  /** Account chains, forward: sent to the zero address (destroyed). */
  | { kind: "burned" }
  | { kind: "unexplored"; stop: StopReason };

export interface Lead {
  kind: LeadKind;
  title: string;
  category: EntityCategory | null;
  address: Address | null;
  /** Traced address next to the lead on the path. */
  via: Address | null;
  txid: string | null;
  /** Output of `txid` holding the funds when the lead is one coin (at rest, not followed). */
  vout?: number | null;
  /** Transaction where the traced funds on the way here were first mixed with other funds:
   * from there on amounts are a pro-rata share (an allocation, not an on-chain fact). */
  mixed_in?: string | null;
  amount: number;
  first_time: number | null;
  hops: number;
  confidence: Confidence;
  claim: Claim;
  /** Txids from the seed to the lead. */
  path: string[];
}

export type FlowRole =
  /** `evidence`: what picked this output as change (the signals, or a CoinJoin change match);
   * absent in traces saved before it was recorded. */
  | { role: "change"; confidence: Confidence; evidence?: string[] }
  | { role: "payment" }
  | { role: "source" };

export interface Flow {
  txid: string;
  hop: number;
  time: number | null;
  from: Address | null;
  to: Address | null;
  /** Coins (txid:vout) the funds moved from and to; links outputs without an address. A bare
   * txid stands for a whole transaction (e.g. funds entering a CoinJoin). */
  from_coin: string | null;
  to_coin: string | null;
  amount: number;
  role: FlowRole;
  peel: boolean;
  note: string | null;
  /** Transaction where the traced funds on this transfer were first mixed with others. */
  mixed_in?: string | null;
}

export interface LabelSeen {
  address: Address;
  entity: string;
  category: EntityCategory;
  claim: Claim;
}

export interface TraceStats {
  txs_examined: number;
  addresses_checked: number;
  fees: number;
  below_threshold: number;
  peel_steps: number;
  /** Peel-chain steps fetched outside the transaction budget (in txs_examined). */
  chain_txs?: number;
  budget_exhausted: boolean;
  /** Address checks that failed (those branches are "not followed: data error"). */
  address_checks_failed?: number;
  /** Address checks skipped because their budget was used up. */
  address_checks_skipped?: number;
  /** Start transactions whose inputs could not all be read to check them (followed anyway; the edge's note says what). */
  start_input_checks_failed?: number;
}

export interface TraceConfig {
  direction: Direction;
  max_hops: number;
  max_txs: number;
  min_amount: number | null;
  check_addresses: boolean;
  stop_confidence: Confidence;
  /** Continuing an earlier trace: only this many sats of the seed are followed. */
  seed_share?: number | null;
  /** Continuing an earlier trace whose funds were mixed in this transaction. */
  mixed_in?: string | null;
  /** Continuing an earlier trace: that trace's seed (for the record only). */
  continued_from?: string | null;
  /** Traced as the chain stood at this block: later spends were ignored. */
  as_of_height?: number | null;
  /** Peel-chain steps followed outside the transaction budget at most (default 250). */
  max_chain_steps?: number | null;
}

/** One output of the seed transaction included in the trace. */
export interface SeedOutput {
  txid: string;
  vout: number;
  address: Address | null;
  /** On-chain value (sats). */
  amount: number;
  time: number | null;
  /** The traced part of it (less when continuing with a share; 0 in old recordings). */
  traced?: number;
}

export interface TraceReport {
  direction: Direction;
  seed: string;
  seed_amount: number;
  /** The outputs the trace started from (forward) or whose funding it traced (backward). */
  seed_outputs: SeedOutput[];
  allocation: string;
  min_amount: number;
  config: TraceConfig;
  /** Largest first. leads + stats.fees + stats.below_threshold = seed_amount. */
  leads: Lead[];
  flows: Flow[];
  labels_seen: LabelSeen[];
  stats: TraceStats;
  /** The largest branches under the minimum, with their coins (at most 50). */
  small_branches?: SmallBranch[];
}

/** A branch under the minimum, not followed. Forward: the coin txid:vout. Backward: the
 * output of txid whose funding was not followed further back. */
export interface SmallBranch {
  txid: string;
  vout: number | null;
  address: Address | null;
  amount: number;
  hop: number;
  mixed_in: string | null;
}

export type NodeKind = "address" | "transaction" | "no_address";

export interface NodeLead {
  /** Index into TraceReport.leads (the main lead here: an endpoint, else the largest). */
  index: number;
  kind: LeadKind;
  title: string;
  /** Total of every lead at this node. */
  amount: number;
  confidence: Confidence;
  /** Other leads that end at the same node (the same address reached more than once). */
  others: number[];
}

export interface GraphNode {
  id: string;
  kind: NodeKind;
  address: string | null;
  txid: string | null;
  label: string;
  seed: boolean;
  hop: number;
  entity: string | null;
  category: EntityCategory | null;
  confidence: Confidence | null;
  lead: NodeLead | null;
  amount_in: number;
  amount_out: number;
}

export interface GraphEdge {
  id: string;
  source: string;
  target: string;
  txid: string;
  hop: number;
  time: number | null;
  amount: number;
  role: FlowRole;
  peel: boolean;
  note: string | null;
}

export interface GraphView {
  nodes: GraphNode[];
  edges: GraphEdge[];
}

export interface TraceView {
  report: TraceReport;
  graph: GraphView;
  /** When the trace was run (unix seconds; absent in old recordings). */
  generated_at?: number;
  /** What the trace was made with (absent in old recordings and saved traces). */
  data?: TraceData | null;
}

/** What a trace was made with, so it can be checked and repeated (views.rs `TraceData`). */
export interface TraceData {
  app_version: string;
  chain: Chain;
  /** The traced chain's data source (with its fallbacks). */
  source: string;
  /** The chain tip when the trace finished: nothing it read is in a later block. */
  tip_height: number | null;
  /** Data came through the local cache (spend status can be up to its lifetime older). */
  cached: boolean;
  labels: LabelData;
  /** Run as the chain stood at this block: later transactions were ignored (address activity
   * counts and contract checks are still today's). */
  as_of_height?: number | null;
  /** The facts this trace read are kept under this id for "Verify facts" (ADR-0016). */
  evidence?: string | null;
}

// ---- verification (crates/ct-verify, ADR-0015/0016) ------------------------------------

/** Wrong: the data the trace used is not what the chain says. Not verified: no source could
 * check it, or the sources disagree. Note: changed since, as the chain allows. */
export type Severity = "mismatch" | "unverified" | "note";

export interface Finding {
  severity: Severity;
  /** A transaction, `txid:output`, or an address. */
  subject: string;
  detail: string;
}

export interface Tally {
  checked: number;
  /** Proved from the chain's own data (hashes, Merkle proofs, proof of work). */
  proved: number;
  /** Confirmed by independent sources agreeing. */
  agreed: number;
  mismatched: number;
  unverified: number;
}

export interface Verification {
  chain: Chain;
  sources: string[];
  verified_at: number;
  trace_tip: number | null;
  transactions: Tally;
  spends: Tally;
  addresses: Tally;
  /** Address histories the trace read, each checked whole against a second source's list. */
  histories?: Tally;
  findings: Finding[];
  /** Kinds of fact not checked yet: while any is listed, the verification does not pass. */
  gaps: string[];
}

/** A trace of this app run (`evidence`), or one saved in a case (`case` + `trace`). */
export interface VerifyRequest {
  evidence?: string | null;
  case?: string | null;
  trace?: string | null;
}

/** The settings as the app shows them: never the key itself. */
export interface SettingsView {
  /** Alchemy key: where Ethereum is read from (ADR-0023). */
  alchemy_key_set: boolean;
  /** Its last four characters. */
  alchemy_key_end: string | null;
  /** After a change: what Alchemy said when the key was tried. */
  alchemy_check?: string;
  /** Infura key: the second source of Ethereum and the rollups in "Verify facts" (ADR-0023, ADR-0026). */
  infura_key_set: boolean;
  /** Its last four characters. */
  infura_key_end: string | null;
  /** After a change: what Infura said when the key was tried. */
  infura_check?: string;
  /** Optional TronGrid key (ADR-0020): faster Tron traces and checks. */
  trongrid_key_set: boolean;
  trongrid_key_end: string | null;
  trongrid_check?: string;
  /** Optional Tronscan key (ADR-0020). */
  tronscan_key_set: boolean;
  tronscan_key_end: string | null;
  tronscan_check?: string;
}

export interface LabelData {
  /** SHA3-256 over every pack's id and digest: one value for all the label data. */
  digest: string;
  labelled_addresses: number;
  packs: PackRef[];
}

/** One label pack as a trace used it. */
export interface PackRef {
  id: string;
  title: string;
  as_of: string | null;
  labels: number;
  origin: "built-in" | "user" | "extra";
  /** File name only (never its folder); a built-in pack's file in data/labels. */
  file: string | null;
  /** SHA3-256 of the pack file. */
  digest: string;
}

/** Progress of a running trace (desktop "trace_progress" events; `trace_progress` command
 * in the browser). */
export interface TraceProgress {
  /** Desktop events: the trace they belong to. */
  id?: string | null;
  txs_examined: number;
  pending: number;
  leads: number;
}

// ---- commands -------------------------------------------------------------------------

/** Every command: name → [request, response]. Same names over Tauri and HTTP. */
export interface Commands {
  status: [Record<string, never>, StatusView];
  resolve: [{ query: string }, ResolveView];
  btc_address: [{ address: string; pages?: number }, AddressView];
  btc_tx: [{ txid: string }, TxView];
  btc_trace: [TraceRequest, TraceView];
  label_lookup: [{ address: string }, LabelView[]];
  label_packs: [Record<string, never>, PackView[]];
  label_add: [AddLabelRequest, LabelView[]];
  update_ofac: [Record<string, never>, OfacUpdateView];
  account_tx: [AccountTxRequest, AccountTxView];
  account_trace: [AccountTraceRequest, AccountTraceView];
  account_address: [AccountAddressRequest, AccountAddressView];
  case_list: [Record<string, never>, CaseListView];
  case_create: [{ title: string; notes?: string | null }, CaseFile];
  case_get: [{ id: string }, CaseFile];
  case_update: [CaseUpdateRequest, CaseFile];
  case_delete: [{ id: string }, null];
  case_add_trace: [CaseAddTraceRequest, CaseFile];
  case_trace: [{ id: string; trace: string }, CaseTraceView];
  case_update_trace: [CaseUpdateTraceRequest, CaseFile];
  case_remove_trace: [{ id: string; trace: string }, CaseFile];
  case_workspace: [{ id: string }, CaseWorkspace];
  case_save_finding: [CaseFindingRequest, CaseFile];
  case_remove_finding: [{ id: string; finding: string }, CaseFile];
  case_add_bookmark: [{ id: string; name: string; target: RecordRef; note?: string }, CaseFile];
  case_remove_bookmark: [{ id: string; bookmark: string }, CaseFile];
  case_activity: [{ id: string; subject?: string | null; limit?: number | null; skip?: number | null }, CaseActivityView];
  case_log: [{ id: string; kind: "report_made"; text: string }, null];
  case_search: [{ query: string; case?: string | null; limit?: number | null }, CaseSearchView];
  case_set_workspace: [CaseWorkspaceRequest, CaseWorkspace];
  case_annotate: [CaseAnnotateRequest, CaseFile];
  case_export: [{ id: string }, CaseExport];
  case_import: [{ bundle: unknown }, CaseFile];
  verify_trace: [VerifyRequest, Verification];
  settings_get: [Record<string, never>, SettingsView];
  settings_set_alchemy_key: [{ key: string }, SettingsView];
  settings_set_infura_key: [{ key: string }, SettingsView];
  settings_set_trongrid_key: [{ key: string }, SettingsView];
  settings_set_tronscan_key: [{ key: string }, SettingsView];
}

// ---- case files (crates/ct-service/src/cases.rs, ADR-0013) ----------------------------

/** Which trace engine made a saved trace. */
export type TraceKind = "bitcoin" | "account";

/** A case without its traces' contents (`case.json`). */
export interface CaseFile {
  format: string;
  version: number;
  id: string;
  title: string;
  notes: string;
  created_at: number;
  updated_at: number;
  next_trace: number;
  traces: CaseTraceEntry[];
  annotations: Annotation[];
  /** Number of the next finding (`f<n>`); never reused. */
  next_finding: number;
  /** Structured findings, in the order they were added (ADR-0036). */
  findings: CaseFinding[];
  next_bookmark: number;
  bookmarks: Bookmark[];
}

/** What a finding or bookmark points to (mirrors `cases::RecordRef`). */
export type RecordRef =
  | { kind: "address"; chain: Chain; address: string }
  | { kind: "transaction"; chain: Chain; txid: string }
  | { kind: "trace"; trace: string }
  /** `lead` is the index in the saved trace's leads (shown from 1). */
  | { kind: "lead"; trace: string; lead: number }
  | { kind: "finding"; finding: string };

/** The investigator's own confidence in an assessment; never computed by ChainTrail. */
export type FindingConfidence = "low" | "moderate" | "high";

/** A structured finding: the observation (with the records it rests on) kept apart from the
 * investigator's assessment. Every text field is the investigator's own words. */
export interface CaseFinding {
  id: string;
  title: string;
  observation: string;
  records: RecordRef[];
  assessment: string;
  confidence: FindingConfidence | null;
  limitations: string;
  questions: string;
  created_at: number;
  updated_at: number;
}

export interface Bookmark {
  id: string;
  name: string;
  target: RecordRef;
  note: string;
  created_at: number;
}

/** Add a finding (`finding` absent) or replace one's fields. */
export interface CaseFindingRequest {
  id: string;
  finding?: string | null;
  /** The finding's `updated_at` the editor started from (conflict if it changed). */
  previous_updated_at?: number | null;
  title: string;
  observation: string;
  records: RecordRef[];
  assessment: string;
  confidence: FindingConfidence | null;
  limitations: string;
  questions: string;
}

export type ActivityKind =
  | "case_created"
  | "case_imported"
  | "case_renamed"
  | "case_notes_changed"
  | "case_exported"
  | "trace_saved"
  | "trace_renamed"
  | "trace_note_changed"
  | "trace_removed"
  | "note_written"
  | "note_changed"
  | "note_removed"
  | "finding_added"
  | "finding_changed"
  | "finding_removed"
  | "bookmark_added"
  | "bookmark_removed"
  | "facts_verified"
  | "report_made"
  | "other";

/** One entry of a case's activity log. */
export interface ActivityView {
  at: number;
  kind: ActivityKind;
  /** `case`, `notes`, `trace:t1`, `note:<chain>:<address|transaction>:<item>`, `finding:f1`, `bookmark:b1`. */
  subject: string;
  text: string;
  /** What was there before (sent only when one subject's entries are asked for). */
  previous: unknown;
  /** Whether it keeps what was there before. */
  restorable: boolean;
  data: unknown;
}

/** Which text of a case a search matched (mirrors `cases::SearchField`). */
export type SearchField =
  | "case_title"
  | "case_notes"
  | "trace_title"
  | "trace_note"
  | "trace_seed"
  | "trace_data"
  | "note_item"
  | "note"
  | "finding_title"
  | "finding_observation"
  | "finding_assessment"
  | "finding_limitations"
  | "finding_questions"
  | "finding_record"
  | "bookmark_name"
  | "bookmark_note"
  | "bookmark_target";

/** One match of a search across cases: where it is, never a claim about the chain. */
export interface SearchHit {
  case_id: string;
  case_title: string;
  field: SearchField;
  /** What holds the match, in words. */
  place: string;
  /** What it is about in the case, if one thing. */
  target: RecordRef | null;
  chain: Chain | null;
  before: string;
  matched: string;
  after: string;
}

export interface CaseSearchView {
  hits: SearchHit[];
  cases: number;
  truncated: boolean;
  /** The query looked like an id, so saved traces' data was searched too. */
  searched_trace_data: boolean;
  problems: string[];
}

export interface CaseActivityView {
  /** Newest first. */
  entries: ActivityView[];
  total: number;
  /** Lines of the log that could not be read. */
  damaged: number;
}

/** A saved trace as the case lists it. */
export interface CaseTraceEntry {
  id: string;
  kind: TraceKind;
  title: string;
  note: string;
  /** When it was saved into the case; the trace ran at `generated_at`. */
  saved_at: number;
  chain: Chain;
  direction: Direction;
  seed: string;
  /** Base units of `symbol` (decimal string). */
  seed_amount: Units;
  symbol: string;
  decimals: number;
  leads: number;
  endpoints: number;
  /** Stopped early, or branches lost to data errors. */
  partial: boolean;
  generated_at: number;
  tip_height: number | null;
  label_digest: string | null;
  app_version: string | null;
  continued_from: string | null;
  /** The request that made it, to run it again. */
  request: TraceRequest | AccountTraceRequest;
}

export type AnnotationTarget = "address" | "transaction";

/** The investigator's own note on an address or transaction: never a label. */
export interface Annotation {
  chain: Chain;
  target: AnnotationTarget;
  /** As trace reports write it. */
  item: string;
  note: string;
  updated_at: number;
}

export interface CaseSummary {
  id: string;
  title: string;
  created_at: number;
  updated_at: number;
  traces: number;
  annotations: number;
  findings: number;
}

export interface CaseListView {
  /** Most recently changed first. */
  cases: CaseSummary[];
  /** Case folders that could not be read. */
  problems: string[];
  folder: string;
}

export interface CaseUpdateRequest {
  id: string;
  title?: string | null;
  notes?: string | null;
  /** The notes the editor started from: refused (`conflict`) if the stored notes differ. */
  previous_notes?: string | null;
}

export interface CaseAddTraceRequest {
  id: string;
  kind: TraceKind;
  request: TraceRequest | AccountTraceRequest;
  view: TraceView | AccountTraceView;
  view_state?: unknown;
  title?: string | null;
  note?: string | null;
}

export interface CaseUpdateTraceRequest {
  id: string;
  trace: string;
  title?: string | null;
  note?: string | null;
  previous_note?: string | null;
  view_state?: unknown;
}

export interface CaseAnnotateRequest {
  id: string;
  chain: Chain;
  target: AnnotationTarget;
  item: string;
  /** Empty removes the note. */
  note: string;
  /** The note the editor started from ("" for a new one). */
  previous?: string | null;
}

/** Where the investigator was in a case (`workspace.json`, ADR-0036): UI state only. */
export interface CaseWorkspace {
  format: string;
  version: number;
  /** When it was last written (0: never). */
  updated_at: number;
  /** The saved trace last opened, if it is still in the case. */
  last_trace: string | null;
  /** What was on screen in that trace. */
  view_state: unknown;
}

export interface CaseWorkspaceRequest {
  id: string;
  last_trace: string;
  view_state?: unknown;
}

/** A saved trace with the case's entry for it. */
export interface CaseTraceView {
  case_id: string;
  case_title: string;
  entry: CaseTraceEntry;
  request: TraceRequest | AccountTraceRequest;
  view: TraceView | AccountTraceView;
  view_state: unknown;
}

/** One case in a single file. */
export interface CaseExport {
  format: string;
  version: number;
  exported_at: number;
  app_version: string;
  case: CaseFile;
  traces: unknown[];
  /** The facts each saved trace read (evidence files' text, by trace id). */
  evidence?: Record<string, string>;
}

// ---- Ethereum and Tron (account chains, ADR-0012) -------------------------------------
//
// Every amount is a whole number of base units of its asset (wei, sun, token units) written
// as a decimal string: wei do not fit a JavaScript number. Format with the BigInt helpers in
// lib/format.ts (`formatUnits`), never with Number arithmetic.

/** Base units of an asset as a decimal string, e.g. "1500000000000000000" (1.5 ETH). */
export type Units = string;

export type AccountChain = Exclude<Chain, "bitcoin">;

/** How the traced part of each payment from a mixed address is chosen (TRACING.md §5). */
export type AllocationRule = "pro_rata" | "fifo" | "lifo" | "libr" | "poison";

export type TransferKind = "native" | "internal" | "token";

/** An asset as the UI shows it (views.rs `AssetView`). */
export interface AssetView {
  symbol: string;
  decimals: number;
  /** Token contract; null for the native coin. */
  contract: string | null;
}

/** An asset as serialised by ct-core (`Asset`): inside trace reports and graphs. */
export interface Asset {
  chain: Chain;
  symbol: string;
  decimals: number;
  contract: Address | null;
}

export interface AccountTxRequest {
  chain: AccountChain;
  hash: string;
}

export interface TransferView {
  /** Position in the transaction. */
  index: number;
  kind: TransferKind;
  from: string;
  to: string;
  from_label: LabelView | null;
  to_label: LabelView | null;
  asset: AssetView;
  amount: Units;
}

export interface AccountTxView {
  chain: AccountChain;
  hash: string;
  block: BlockRef | null;
  success: boolean;
  from: string;
  /** null for a contract creation. */
  to: string | null;
  from_label: LabelView | null;
  to_label: LabelView | null;
  /** Fee in the native coin's base units. */
  fee: Units;
  fee_asset: AssetView;
  /** The selector or the name the source gave. */
  method: string | null;
  /** The method decoded (Ethereum, ADR-0024): a fact only when `basis.kind` is `verified_abi`. */
  method_name?: MethodNameView | null;
  transfers: TransferView[];
  /** The source lists no ether moved by contracts on this chain (Arbitrum One, OP Mainnet; ADR-0026). */
  internal_unlisted?: boolean;
}

export type MethodBasis =
  | { kind: "verified_abi" }
  | { kind: "proxy_implementation"; implementation: string }
  | { kind: "signature_database"; others: number };

export interface MethodNameView {
  selector: string;
  /** The function's name, e.g. `transfer`. */
  name: string;
  /** Its full signature, e.g. `transfer(address,uint256)`. */
  signature: string;
  basis: MethodBasis;
}

export interface AccountTraceRequest {
  chain: AccountChain;
  hash: string;
  /** The recipient whose funds are followed (forward) or traced back (backward). */
  to: string;
  /** Token contract; null or empty for the native coin. */
  token?: string | null;
  direction: Direction;
  max_hops?: number | null;
  /** Most addresses whose history is read. */
  max_addresses?: number | null;
  /** Most movements read of one address's history. */
  max_history?: number | null;
  /** Minimum branch in base units of the seed asset. */
  min_units?: Units | null;
  rule?: AllocationRule | null;
  check_addresses?: boolean | null;
  /** Continue an earlier trace: follow only this much (base units). */
  share_units?: Units | null;
  mixed_in?: string | null;
  continued_from?: string | null;
  /** Trace as the chain stood at this block (a saved trace re-run at its recorded tip). */
  as_of_height?: number | null;
}

export interface AccountTraceConfig {
  direction: Direction;
  max_hops: number;
  max_addresses: number;
  max_history: number;
  min_amount: Units | null;
  rule: AllocationRule;
  check_addresses: boolean;
  stop_confidence: Confidence;
  seed_share: Units | null;
  mixed_in: string | null;
  continued_from: string | null;
  /** Traced as the chain stood at this block: later movements were ignored. */
  as_of_height?: number | null;
}

export interface AccountLead {
  kind: LeadKind;
  title: string;
  category: EntityCategory | null;
  address: Address | null;
  /** The traced address next to this lead on the path. */
  via: Address | null;
  /** The transfer's transaction that reached the lead (on its first route). */
  tx_hash: string | null;
  asset: Asset;
  /** Traced amount in base units of `asset`. */
  amount: Units;
  /** How much of the seed amount this lead stands for (seed-asset units); equal to
   * `amount` unless the funds were swapped on the way. */
  seed_equivalent: Units;
  /** How much of `amount` is traced funds whatever the allocation rule (the rule-independent
   * lower bound, TRACING.md §5): equal to `amount` when the funds were never mixed or mixed
   * only with funds too small to replace them (dust); "0" after a swap. Missing in reports
   * from before it existed. */
  certain?: Units;
  first_time: number | null;
  hops: number;
  confidence: Confidence;
  claim: Claim;
  path: string[];
  /** Transaction where the traced funds were first mixed with other funds (or swapped):
   * from there on amounts are allocations under the trace's rule. */
  mixed_in: string | null;
  /** Forward, at a labelled bridge: each transfer into it on the way and the deposit the
   * bridge recorded for it (ADR-0025). Absent elsewhere and in older reports. */
  bridge_exits?: BridgeExit[];
}

export type BridgeProtocol =
  | "op_stack"
  | "arbitrum"
  | "polygon_pos"
  | "scroll"
  | "linea"
  | "starknet"
  | "ronin"
  | "zksync"
  | "hop"
  | "hop_cctp"
  | "synapse"
  | "synapse_and_swap"
  | "wormhole"
  | "wormhole_with_payload";

/** A deposit as the bridge contract's event records it on the chain the funds leave: an
 * on-chain fact about what the contract recorded (mirrors `ct_core::BridgeDeposit`). */
export interface BridgeDeposit {
  /** Log index of the event. */
  index: number;
  protocol: BridgeProtocol;
  /** The contract that recorded it. */
  contract: Address;
  /** A second contract whose event the record rests on (Arbitrum ether deposits). */
  relay?: Address | null;
  /** As the event names it (Arbitrum names a contract by its alias); absent where the record
   * names none (Hop, ADR-0031): it is then the transfer's by the rule for such records. */
  depositor?: Address | null;
  /** Who receives on the other chain (an address there). */
  recipient: string;
  token?: Address | null;
  /** The token on the other chain, when the event names it. */
  remote_token?: string | null;
  amount: Units;
  /** The fee the deposit paid with it, as its record says (ADR-0028); absent when none. */
  fee?: DepositFee;
  /** The transaction the deposit creates on the chain it goes to, derived from this
   * receipt's records (ADR-0026); absent where the app cannot derive it. */
  arrival?: ArrivalRef | null;
  /** A withdrawal from a rollup: what Ethereum's portal or outbox knows it by (ADR-0027). */
  withdrawal?: WithdrawalRef | null;
  /** The chain the record names by id, where one bridge serves several (ZKsync, ADR-0030;
   * Hop, ADR-0031). */
  to_chain?: ToChain | null;
  /** The swap the record asks for on the chain it goes to (Synapse's `TokenDepositAndSwap`,
   * Hop's minimum and deadline; ADR-0032): what the record states, not what happens there. */
  swap?: SwapAsk | null;
  /** What a Wormhole record states in Wormhole's own terms (ADR-0033). */
  wormhole?: WormholeMessage | null;
}

/** Mirrors `ct_core::WormholeMessage` (ADR-0033). */
export interface WormholeMessage {
  /** The core contract's count of the token bridge's messages. */
  sequence: number;
  /** The record's amount and fee in Wormhole's units (the token's base units cut to at most 8
   * decimals). */
  amount: Units;
  fee: Units;
  /** The token's `decimals()` at the block, which scaled them to base units. */
  decimals: number;
  /** A Wormhole-wrapped token's home: Wormhole's chain id and the token's 32-byte word there. */
  origin?: { chain: number; address: string } | null;
  /** The bytes a transfer-with-payload carries for its recipient contract. */
  payload?: { len: number; keccak: string } | null;
  /** The core contract's message fee at the block, in wei (read before and after it). */
  message_fee?: Units | null;
}

/** Mirrors `ct_core::SwapAsk`: decimal strings of the record's 256-bit words. */
export interface SwapAsk {
  /** Synapse: the indexes, in its pool there, of the token swapped from and to. */
  indexes?: [number, number] | null;
  /** The least the swap is to give, in base units of the token there. */
  min_out: string;
  /** Until when the swap may be made, as recorded (a unix time). */
  deadline: string;
}

/** Mirrors `ct_core::ToChain`. */
export interface ToChain {
  /** The chain id the record names (on-chain fact). */
  id: number;
  /** Whose numbering `id` is in: EIP-155's (absent) or Wormhole's own (ADR-0033). */
  numbering?: "eip155" | "wormhole";
  /** The chain's contract whose request names the recipient: the one Ethereum's Bridgehub
   * names for `id` at the deposit's block. */
  contract?: Address | null;
}

/** Mirrors `ct_core::DepositFee`: what a deposit paid besides its amount, in the deposited
 * asset (ADR-0028; Hop's relayer fee, ADR-0031). */
export interface DepositFee {
  /** Stated by the record: the transfer into the bridge is the amount plus this. */
  stated?: Units;
  /** The bridge kept a fee its record does not state: the transfer is at least the amount. */
  unstated?: boolean;
  /** Where the bridge refunds the part of the fee it does not use. */
  refund_to?: string;
}

/** Mirrors `ct_core::WithdrawalRef`: computed from the rollup's records, never searched for. */
export interface WithdrawalRef {
  /** Where it is finalized (Ethereum). */
  chain: Chain;
  /** The rollup's portal (OP Stack) or outbox (Arbitrum) there. */
  contract: string;
  /** The OP Stack withdrawal hash, or Arbitrum's outbox position (32-byte hex). */
  id: string;
  /** OP Stack withdrawals through the messenger: the hash Ethereum's messenger relays it under. */
  message?: string | null;
}

/** Mirrors `ct_core::ArrivalRef`: computed from the deposit's records, never searched for. */
export interface ArrivalRef {
  chain: Chain;
  tx_hash: string;
}

/** Funds a deposit brought to its recipient on the other chain (mirrors `ct_core::BridgeArrival`):
 * a fact of that chain. */
export interface BridgeArrival {
  chain: Chain;
  tx_hash: string;
  block_height: number;
  time: number;
  recipient: Address;
  asset: Asset;
  amount: Units;
  /** The event that records the delivery (log index), when a contract passed the funds on (the OP
   * Stack standard bridges, the portal, Arbitrum's bridge); absent when the transaction itself
   * carried them. */
  event_index?: number | null;
  /** For a withdrawal: the one this Ethereum transaction finalizes (ADR-0027). */
  withdrawal?: WithdrawalRef | null;
}

/** What the chain a deposit went to shows for it (mirrors `ct_core::ArrivalOutcome`). */
export type ArrivalOutcome =
  | ({ status: "arrived" } & BridgeArrival)
  | { status: "not_delivered"; chain: Chain; tx_hash: string; reason: string }
  | { status: "unknown"; reason: string };

/** Ether a bridge's contract wrapped as WETH before its record of WETH (mirrors
 * `ct_trace::account::Wrap`): WETH9's `Deposit` log, an on-chain fact. */
export interface Wrap {
  /** The WETH contract. */
  weth: Address;
  /** The `Deposit` log's index in the receipt. */
  index: number;
  /** The bridge's contract it credited. */
  credited: Address;
  /** Other wraps of the same amount crediting the bridge: which is this ether's is not known. */
  others: number;
  /** Wormhole: the part below its units (10^10 wei) its token bridge sent back to the sender. */
  returned?: Units | null;
  /** Wormhole: the core's message fee at the block, passed on to the core out of the ether. */
  message_fee?: Units | null;
}

export type BridgeOutcome =
  | {
      status: "recorded";
      /** The recording contract's label: which chain the bridge leads to is an attribution. */
      destination: string;
      destination_claim: Claim;
      deposit: BridgeDeposit;
      /** Other matching records that say the same (recipient, chain, token, amount, fee). */
      identical: number;
      /** The transfer was ether and the record is of WETH: the bridge's contract wrapped it
       * first (ADR-0032). Absent otherwise. */
      wrap?: Wrap | null;
    }
  /** Several matching records that differ: which is this transfer's is not known. */
  | { status: "ambiguous"; recipients: string[] }
  | { status: "not_recorded"; reason: string };

/** A transfer into a bridge that carried traced funds, and what the bridge recorded for it. */
export interface BridgeExit {
  tx_hash: string;
  from: Address;
  bridge: Address;
  asset: Asset;
  /** Traced part of the transfer. */
  amount: Units;
  /** The whole transfer. */
  transfer_amount: Units;
  outcome: BridgeOutcome;
  /** What the chain the recorded deposit went to shows for it (ADR-0026), when it was looked up. */
  arrival?: ArrivalOutcome | null;
}

export type AccountFlowRole = { role: "payment" } | { role: "swap" } | { role: "source" };

export interface AccountFlow {
  tx_hash: string;
  hop: number;
  time: number | null;
  from: Address;
  to: Address;
  asset: Asset;
  /** Traced part of the transfer (base units of `asset`). */
  amount: Units;
  /** The whole transfer as on chain. */
  transfer_amount: Units;
  seed_equivalent: Units;
  /** Part of `amount` that is traced funds whatever the rule (see `AccountLead.certain`). */
  certain?: Units;
  role: AccountFlowRole;
  note: string | null;
  mixed_in: string | null;
  /** Both sides of a swap: the contract that swapped. */
  swap?: SwapVia | null;
}

export interface SwapVia {
  contract: Address;
  /** Its label, or its verified contract name, when known. */
  name: string | null;
}

export interface AccountTraceStats {
  /** Address histories read. */
  histories: number;
  /** History pages and transactions fetched. */
  requests: number;
  addresses_checked: number;
  /** Traced value paid as transaction fees (seed-asset units). */
  fees: Units;
  /** Traced value in branches below the minimum (seed-asset units). */
  below_threshold: Units;
  /** Credits the outflows needed that the histories did not show (counted as untraced). */
  shortfalls: number;
  /** Replay corrections that could not be taken back (seed-asset units). */
  over_allocated: Units;
  budget_exhausted: boolean;
  swaps: number;
  /** Addresses whose ether the source does not list (paid by contracts) was placed by their
   * balance at blocks (ADR-0026); absent in traces made before. */
  unlisted_placed?: number;
}

export interface AccountSmallBranch {
  tx_hash: string;
  /** Sender and recipient of the transfer in both directions (backward, `from` is the
   * source the branch would continue to). */
  from: Address;
  to: Address;
  asset: Asset;
  /** Traced share, in `asset`. */
  amount: Units;
  /** The same share in the seed asset. */
  seed_equivalent: Units;
  hop: number;
  /** Set when the share is an allocation. */
  mixed_in: string | null;
}

export interface AccountTraceReport {
  chain: AccountChain;
  direction: Direction;
  /** "txhash → address (asset)". */
  seed: string;
  seed_asset: Asset;
  seed_amount: Units;
  /** The seed transfer as on chain (the traced seed_amount is less when continuing a share). */
  seed_tx: string;
  seed_from: Address;
  seed_to: Address;
  seed_time: number | null;
  seed_transfer_amount: Units;
  min_amount: Units;
  config: AccountTraceConfig;
  /** The rule's short name: "pro-rata", "fifo", "lifo", "libr", "poison". */
  allocation: string;
  /** Largest first (by seed equivalent). */
  leads: AccountLead[];
  flows: AccountFlow[];
  labels_seen: LabelSeen[];
  stats: AccountTraceStats;
  small_branches?: AccountSmallBranch[];
}

export interface AccountNodeLead {
  index: number;
  kind: LeadKind;
  title: string;
  confidence: Confidence;
  seed_equivalent: Units;
  others: number[];
}

export interface AccountGraphNode {
  id: string;
  address: string;
  label: string;
  seed: boolean;
  hop: number;
  entity: string | null;
  category: EntityCategory | null;
  confidence: Confidence | null;
  lead: AccountNodeLead | null;
  /** Traced value in and out, as seed-asset equivalents. */
  equiv_in: Units;
  equiv_out: Units;
}

export interface AccountGraphEdge {
  id: string;
  source: string;
  target: string;
  tx_hash: string;
  hop: number;
  time: number | null;
  asset: Asset;
  amount: Units;
  seed_equivalent: Units;
  /** Part of `amount` that is traced funds whatever the rule. */
  certain?: Units;
  role: AccountFlowRole;
  note: string | null;
  mixed_in: string | null;
  swap?: SwapVia | null;
}

export interface AccountGraphView {
  nodes: AccountGraphNode[];
  edges: AccountGraphEdge[];
}

export interface AccountTraceView {
  report: AccountTraceReport;
  graph: AccountGraphView;
  generated_at?: number;
  data?: TraceData | null;
}

export interface AccountAddressRequest {
  chain: AccountChain;
  address: string;
  /** Continue from an earlier page (`next` of the previous view). */
  cursor?: string | null;
}

export interface AccountSummaryView {
  is_contract: boolean;
  /** Name in the verified source code: a fact about the code, not who runs it. */
  contract_name: string | null;
  /** Where the name comes from (`sourcify.dev`); absent or null: the data source gave it. */
  contract_name_source?: string | null;
  tx_count: number;
  token_transfer_count: number;
  /** The counts are lower bounds: the source counted only this far. */
  tx_count_at_least?: boolean;
  token_transfer_count_at_least?: boolean;
  /** Native balance in base units. */
  balance: Units;
  first_seen: number | null;
  last_seen: number | null;
}

/** One movement of the address, as its activity list shows it. */
export interface AddressTransferView {
  tx_hash: string;
  block_height: number;
  time: number;
  /** For this address; "self" when it paid itself. */
  direction: "in" | "out" | "self";
  counterparty: string;
  counterparty_label: LabelView | null;
  kind: TransferKind;
  asset: AssetView;
  amount: Units;
}

export interface AccountAddressView {
  chain: AccountChain;
  address: string;
  native: AssetView;
  summary: AccountSummaryView;
  labels: LabelView[];
  /** Most recent movements of every asset, newest first. */
  transfers: AddressTransferView[];
  /** Cursor for older movements; null when there are no more. */
  next: string | null;
  /** Current token balances (first page only). Spam tokens are included: flag look-alikes. */
  tokens?: TokenBalanceView[] | null;
  /** Why the token balances could not be listed. */
  tokens_error?: string | null;
}

export interface TokenBalanceView {
  asset: AssetView;
  /** Base units (decimal string). */
  amount: Units;
}
