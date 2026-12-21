//! Scenario evaluation: assemble an owned evaluation context from scenario
//! JSON, run the consensus reduce path (`reduce_expr_traced_with_cost`, or
//! `verify_spending_proof_with_context_and_cost` when a proof is supplied),
//! and render the outcome.
//!
//! The context assembly mirrors
//! `ergo-validation/src/tx/script/mod.rs::validate_scripts` field-for-field;
//! the difference is only where the inputs come from (JSON, not wire boxes).

use ergo_ser::address::{encode_p2s, NetworkPrefix};
use ergo_sigma::evaluator::{reduce_expr_traced_with_cost, EvalBox, ReductionContext, TraceEntry};
use ergo_sigma::reduce::verify_spending_proof_with_context_and_cost;
use serde::Serialize;

use crate::box_build::build_eval_box;
use crate::scenario::{Scenario, ScenarioBox};
use crate::{compile, inspect, SandboxError};

/// Default cost budget: the consensus `max_block_cost` (default voted param,
/// `ergo-validation/src/context.rs:47`; matches the tooling-API design §3.4).
pub const DEFAULT_COST_LIMIT: u64 = 8_001_091;

/// The decided outcome of a sandbox evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// Script reduced to `TrivialProp(true)`.
    Pass,
    /// Script reduced to `TrivialProp(false)`.
    Fail,
    /// Script raised a runtime exception (failed `Option.get`, out-of-range
    /// index, cost exceeded, …) — see [`EvalOutcome::error`].
    Error,
    /// Script reduced to a sigma proposition that needs a spending proof;
    /// see [`EvalOutcome::reduced_to`].
    NeedsProof,
    /// A supplied spending proof verified against the proposition.
    ProofAccepted,
    /// A supplied spending proof failed verification.
    ProofRejected,
}

/// One evaluator trace step (a `val` binding, an `If` condition, or a
/// sigma-protocol child result).
/// A value the evaluator computed for one node of the tree, keyed by the
/// node's preorder id (the id the compiler's source map speaks).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueLine {
    pub ir_id: u64,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TraceLine {
    /// What was evaluated.
    pub label: String,
    /// Rendered intermediate value.
    pub value: String,
}

/// One cost-charging step (feature `cost-trace`).
#[derive(Debug, Clone, Serialize)]
pub struct CostLine {
    /// Cost source (opcode name, `Crypto:N`, …).
    pub label: String,
    /// Cost added at this step (JitCost units).
    pub delta: u64,
    /// Running total after this step.
    pub total: u64,
}

/// The full outcome of one scenario evaluation.
#[derive(Debug, Clone, Serialize)]
pub struct EvalOutcome {
    #[serde(flatten)]
    pub claim: crate::claim::ClaimMetadata,
    /// The decided verdict.
    pub verdict: Verdict,
    /// Runtime evaluation error text, when the script raised one.
    pub error: Option<String>,
    /// Block-cost units consumed (JIT model, as the node accounts them).
    pub cost: u64,
    /// The budget [`EvalOutcome::cost`] was charged against.
    pub cost_limit: u64,
    /// Pretty rendering of the reduced `SigmaBoolean` (when reduction
    /// succeeded) — e.g. `AND(ProveDlog(0274…), GE(HEIGHT, 1000))`.
    pub reduced_to: Option<String>,
    /// Evaluator trace (bindings, branches, sigma children).
    pub trace: Vec<TraceLine>,
    /// Every evaluated node's value, in evaluation order (a node inside a
    /// lambda appears once per call).
    pub values: Vec<ValueLine>,
    /// The spending proof this run used — supplied, or made from `secrets`
    /// / `parties` — as hex; what a transaction input would carry.
    pub proof: Option<String>,
    /// Per-step cost breakdown (requires the `cost-trace` feature).
    #[cfg(feature = "cost-trace")]
    pub cost_breakdown: Vec<CostLine>,
    /// The evaluated tree's canonical bytes, hex (echo for the UI).
    pub tree_hex: String,
    /// Pay-to-script address of the evaluated tree.
    pub p2s_address: String,
}

/// Evaluate a scenario end to end.
///
/// Error returns mean marshalling failed (bad hex, uncompilable source,
/// malformed scenario) — a script that *ran and failed* is a normal
/// [`EvalOutcome`] with [`Verdict::Error`] or [`Verdict::Fail`].
pub fn eval_scenario(sc: &Scenario) -> Result<EvalOutcome, SandboxError> {
    // AVL+ references become prover-made digests and proofs first.
    let resolved = crate::avl::resolved(sc)?;
    let sc = &resolved;
    // 1. Resolve the tree under evaluation + the address network.
    let network = parse_network(sc.network.as_deref())?;
    let tree_bytes: Vec<u8> = match (&sc.tree, &sc.source) {
        (Some(_), Some(_)) => {
            return Err(SandboxError::Scenario(
                "supply either `tree` or `source`, not both".into(),
            ))
        }
        (None, None) => {
            return Err(SandboxError::Scenario(
                "supply a `tree` (hex) or `source` (ErgoScript)".into(),
            ))
        }
        (Some(hex_str), None) => {
            hex::decode(hex_str.trim()).map_err(|source| SandboxError::Hex {
                field: "tree",
                source,
            })?
        }
        (None, Some(src)) => {
            if sc.params.is_empty() {
                compile::compile_source(
                    src,
                    sc.tree_version,
                    network.unwrap_or(NetworkPrefix::Mainnet),
                )?
                .tree_bytes
            } else {
                compile::compile_with_params(
                    src,
                    &sc.params,
                    sc.tree_version,
                    network.unwrap_or(NetworkPrefix::Mainnet),
                )
                .map_err(|e| SandboxError::Scenario(e.to_string()))?
                .tree_bytes
            }
        }
    };

    let tree = crate::inspect::parse_tree_complete(&tree_bytes)?;

    // 2. Box collections. SELF is ALWAYS INPUTS(0) — the invariant
    // `CONTEXT.INPUTS(0) == SELF` relies on. An omitted `inputs` list
    // defaults to `[self]`; an explicit `inputs` list is a proposal for
    // INPUTS(1..), prepended with the self box. To override the spent box's
    // other fields, use `selfBox`.
    let (self_box, inputs): (EvalBox, Vec<EvalBox>) = match sc.self_index {
        Some(i) => {
            if sc.self_box.is_some() {
                return Err(SandboxError::Scenario(
                    "supply either `selfIndex` or `selfBox`, not both".into(),
                ));
            }
            if i >= sc.inputs.len() {
                return Err(SandboxError::Scenario(format!(
                    "`selfIndex` {i} is out of range for {} inputs",
                    sc.inputs.len()
                )));
            }
            let mut inputs: Vec<EvalBox> = Vec::with_capacity(sc.inputs.len());
            for (k, b) in sc.inputs.iter().enumerate() {
                // SELF falls back to the tree under evaluation only when the
                // input omits its own `ergoTree`. A listed script is the box's
                // real script and wins: `SELF.propositionBytes` (and
                // `INPUTS(selfIndex).propositionBytes`) must answer with it
                // even when a probe or fixed `source` is evaluated against it.
                let omits_tree = b
                    .ergo_tree
                    .as_deref()
                    .map_or(true, |t| t.trim().is_empty());
                let default_tree = if k == i && omits_tree {
                    Some(tree_bytes.as_slice())
                } else {
                    None
                };
                inputs.push(build_eval_box("inputs", b, default_tree).map_err(index_err(k))?);
            }
            (inputs[i].clone(), inputs)
        }
        None => {
            let default_self = ScenarioBox::default();
            let self_box = build_eval_box(
                "selfBox",
                sc.self_box.as_ref().unwrap_or(&default_self),
                Some(&tree_bytes),
            )?;
            let mut inputs: Vec<EvalBox> = Vec::with_capacity(sc.inputs.len() + 1);
            inputs.push(self_box.clone());
            for (k, b) in sc.inputs.iter().enumerate() {
                inputs.push(build_eval_box("inputs", b, None).map_err(index_err(k))?);
            }
            (self_box, inputs)
        }
    };
    let outputs: Vec<EvalBox> = sc
        .outputs
        .iter()
        .enumerate()
        .map(|(i, b)| build_eval_box("outputs", b, None).map_err(index_err(i)))
        .collect::<Result<_, _>>()?;
    let data_inputs: Vec<EvalBox> = sc
        .data_inputs
        .iter()
        .enumerate()
        .map(|(i, b)| build_eval_box("dataInputs", b, None).map_err(index_err(i)))
        .collect::<Result<_, _>>()?;

    // 3. Context variables (BTreeMap iteration is sorted by var id, so the
    // IndexMap insertion order is deterministic).
    let extension = sc
        .context_vars
        .iter()
        .map(|(id, tv)| {
            let (tpe, value) = crate::scenario::parse_typed_value(&tv.r#type, &tv.value)?;
            Ok((*id, (tpe, value)))
        })
        .collect::<Result<indexmap::IndexMap<u8, (_, _)>, SandboxError>>()?;
    // Every input's own extension (for `getVarFromInput`); the spending
    // proof's extension belongs to the SELF input, so
    // `getVarFromInput(selfIndex, id)` answers like `getVar(id)`, with the
    // scenario's `contextVars` taking precedence there.
    let mut input_extensions = vec![indexmap::IndexMap::new(); inputs.len()];
    // Scenario inputs map to evaluation inputs directly under `selfIndex`,
    // and one place later under `selfBox` (which sits at index 0).
    let shift = usize::from(sc.self_index.is_none());
    for (i, sb) in sc.inputs.iter().enumerate() {
        let Some(slot) = input_extensions.get_mut(i + shift) else {
            break;
        };
        for (id, tv) in &sb.extension {
            let (tpe, value) = crate::scenario::parse_typed_value(&tv.r#type, &tv.value)?;
            slot.insert(*id, (tpe, value));
        }
    }
    let self_idx = sc.self_index.unwrap_or(0);
    if let Some(slot) = input_extensions.get_mut(self_idx) {
        for (id, v) in &extension {
            slot.insert(*id, v.clone());
        }
    }

    // 4. Pre-header + miner key.
    let miner_pubkey: [u8; 33] = match &sc.miner_pubkey {
        Some(s) => hex::decode(s.trim())
            .map_err(|source| SandboxError::Hex {
                field: "minerPubkey",
                source,
            })?
            .try_into()
            .map_err(|v: Vec<u8>| {
                SandboxError::Scenario(format!("`minerPubkey` must be 33 bytes, got {}", v.len()))
            })?,
        None => [0u8; 33],
    };
    let ph = sc.pre_header.clone().unwrap_or_default();
    let pre_header_parent_id: [u8; 32] = match &ph.parent_id {
        Some(s) => hex::decode(s.trim())
            .map_err(|source| SandboxError::Hex {
                field: "preHeader.parentId",
                source,
            })?
            .try_into()
            .map_err(|v: Vec<u8>| {
                SandboxError::Scenario(format!(
                    "`preHeader.parentId` must be 32 bytes, got {}",
                    v.len()
                ))
            })?,
        None => [0u8; 32],
    };

    // 4b. Headers, newest first; the pre-block UTXO root is the newest
    // header's state root with all operations allowed (Scala
    // `ErgoInterpreter.avlTreeFromDigest`).
    if sc.headers.len() > 10 {
        return Err(SandboxError::Scenario(format!(
            "at most 10 headers, got {}",
            sc.headers.len()
        )));
    }
    let headers: Vec<ergo_sigma::evaluator::EvalHeader> = sc
        .headers
        .iter()
        .enumerate()
        .map(|(i, h)| eval_header(i, h))
        .collect::<Result<_, _>>()?;
    let last_block_utxo_root = headers.first().map(|h| ergo_ser::sigma_value::AvlTreeData {
        digest: h.state_root.to_vec(),
        insert_allowed: true,
        update_allowed: true,
        remove_allowed: true,
        key_length: 32,
        value_length_opt: None,
    });

    // 5. The reduction context — same shape validate_scripts assembles.
    let ctx = ReductionContext {
        height: sc.height,
        self_box: Some(&self_box),
        self_creation_height: self_box.creation_height,
        outputs: &outputs,
        inputs: &inputs,
        data_inputs: &data_inputs,
        miner_pubkey,
        pre_header_timestamp: ph.timestamp.unwrap_or(0),
        pre_header_version: ph.version.unwrap_or(0),
        pre_header_parent_id,
        pre_header_n_bits: ph.n_bits.unwrap_or(0),
        pre_header_votes: ph.votes.unwrap_or([0u8; 3]),
        extension,
        input_extensions: &input_extensions,
        last_headers: &headers,
        last_block_utxo_root,
        activated_script_version: sc.activated_script_version.unwrap_or(3),
        ergo_tree_version: tree.version,
        validation_settings: Default::default(),
    };

    // 6. Bounded cost budget (never `recording_only()` — this is a
    // code-execution surface). The diagnostic reduction and the proof
    // verification each get their OWN budget-fresh accumulator: the verify
    // path re-evaluates the tree internally, and `CostAccumulator` is
    // additive — sharing one accumulator would double-charge the preview
    // pass and could reject a spend that fits the budget on a single
    // evaluation (what the consensus path actually charges).
    let limit = sc.cost_limit.unwrap_or(DEFAULT_COST_LIMIT);
    let new_accumulator = || -> Result<ergo_primitives::cost::CostAccumulator, SandboxError> {
        Ok(ergo_primitives::cost::CostAccumulator::new(
            ergo_primitives::cost::JitCost::from_block_cost(limit)
                .map_err(|_| SandboxError::CostLimit(limit))?,
        ))
    };
    let mut cost = new_accumulator()?;

    // 7. Diagnostic reduction, with the semantic trace. With the
    // `cost-trace` feature, capture the per-step cost breakdown from the
    // global recorder.
    #[cfg(feature = "cost-trace")]
    ergo_sigma::cost_trace::enable();
    ergo_sigma::value_trace::enable(&tree.body);
    let (reduced, entries) =
        reduce_expr_traced_with_cost(&tree.body, &ctx, &tree.constants, &mut cost);
    let values: Vec<ValueLine> = ergo_sigma::value_trace::take()
        .unwrap_or_default()
        .into_iter()
        .map(|e| ValueLine {
            ir_id: e.id,
            value: e.value,
        })
        .collect();
    #[cfg(feature = "cost-trace")]
    let cost_breakdown: Vec<CostLine> = ergo_sigma::cost_trace::take()
        .unwrap_or_default()
        .entries
        .into_iter()
        .map(|e| CostLine {
            label: e.label,
            delta: e.delta,
            total: e.total,
        })
        .collect();

    let mut outcome = EvalOutcome {
        claim: crate::claim::ClaimMetadata::SIMULATION,
        verdict: Verdict::Error,
        error: None,
        cost: cost.total_block_cost(),
        cost_limit: limit,
        reduced_to: None,
        trace: entries
            .into_iter()
            .map(|TraceEntry { label, value }| TraceLine { label, value })
            .collect(),
        values,
        proof: None,
        #[cfg(feature = "cost-trace")]
        cost_breakdown,
        tree_hex: hex::encode(&tree_bytes),
        p2s_address: encode_p2s(network.unwrap_or(NetworkPrefix::Mainnet), &tree_bytes),
    };

    // Reduction failure: a runtime exception (or budget exhaustion) is a
    // normal outcome, not a marshalling error.
    let proposition = match reduced {
        Ok(sb) => {
            outcome.reduced_to = Some(inspect::sigma_boolean_pretty(&sb));
            sb
        }
        Err(e) => {
            outcome.error = Some(e.to_string());
            return Ok(outcome);
        }
    };

    outcome.verdict = match &proposition {
        ergo_ser::sigma_value::SigmaBoolean::TrivialProp(true) => Verdict::Pass,
        ergo_ser::sigma_value::SigmaBoolean::TrivialProp(false) => Verdict::Fail,
        _ => Verdict::NeedsProof,
    };

    // 8. Optional proof verification through the FULL consensus path
    // (pre-reduction checks + deserialize-substitution cost + trivial fast
    // path + evaluator + crypto verify) with a FRESH accumulator — this is
    // the authoritative spend cost; the diagnostic pass above is a preview.
    let message: Vec<u8> = match &sc.message {
        Some(m) => hex::decode(m.trim()).map_err(|source| SandboxError::Hex {
            field: "message",
            source,
        })?,
        None => Vec::new(),
    };
    // A supplied proof, or one PRODUCED from the scenario's secrets by the
    // node's wallet prover for the proposition the script reduced to.
    let proof_bytes: Option<Vec<u8>> = match &sc.proof {
        Some(proof_hex) => {
            Some(
                hex::decode(proof_hex.trim()).map_err(|source| SandboxError::Hex {
                    field: "proof",
                    source,
                })?,
            )
        }
        None if (!sc.secrets.is_empty() || !sc.parties.is_empty())
            && outcome.verdict == Verdict::NeedsProof =>
        {
            let made = if sc.secrets.is_empty() {
                crate::prove::prove_parties(&proposition, &sc.parties, &message)
            } else {
                crate::prove::prove(&proposition, &sc.secrets, &message)
            };
            match made {
                Ok(p) => Some(p),
                Err(e) => {
                    outcome.error = Some(format!("no proof from these secrets: {e}"));
                    None
                }
            }
        }
        None => None,
    };
    if let Some(proof_bytes) = proof_bytes {
        outcome.proof = Some(hex::encode(&proof_bytes));
        let mut verify_cost = new_accumulator()?;
        match verify_spending_proof_with_context_and_cost(
            &tree,
            &proof_bytes,
            &message,
            &ctx,
            &mut verify_cost,
        ) {
            Ok(true) => outcome.verdict = Verdict::ProofAccepted,
            Ok(false) => outcome.verdict = Verdict::ProofRejected,
            Err(e) => {
                outcome.verdict = Verdict::Error;
                outcome.error = Some(e.to_string());
            }
        }
        outcome.cost = verify_cost.total_block_cost();
    }

    Ok(outcome)
}

// ── helpers ──────────────────────────────────────────────────────────────────

/// Prefix a box-marshalling error with the box's index in its collection.
fn index_err(i: usize) -> impl Fn(SandboxError) -> SandboxError {
    move |e| match e {
        SandboxError::Hex { field, source } => SandboxError::Hex { field, source },
        other => SandboxError::Scenario(format!("[{i}] {}", other)),
    }
}

fn parse_network(name: Option<&str>) -> Result<Option<NetworkPrefix>, SandboxError> {
    match name {
        None => Ok(None),
        Some("mainnet") => Ok(Some(NetworkPrefix::Mainnet)),
        Some("testnet") => Ok(Some(NetworkPrefix::Testnet)),
        Some(other) => Err(SandboxError::Scenario(format!(
            "unknown network `{other}` (expected `mainnet` or `testnet`)"
        ))),
    }
}

fn fixed<const N: usize>(
    what: &str,
    i: usize,
    v: &Option<String>,
) -> Result<[u8; N], SandboxError> {
    let Some(s) = v else { return Ok([0u8; N]) };
    let bytes = hex::decode(s.trim())
        .map_err(|e| SandboxError::Scenario(format!("headers[{i}].{what} hex: {e}")))?;
    bytes
        .try_into()
        .map_err(|_| SandboxError::Scenario(format!("headers[{i}].{what}: {N} bytes expected")))
}

/// A scenario header as the evaluator sees it; absent fields are zero
/// (points: the encoding of a zero point, `02 00…`).
fn eval_header(
    i: usize,
    h: &crate::scenario::HeaderSpec,
) -> Result<ergo_sigma::evaluator::EvalHeader, SandboxError> {
    let pow_distance = match &h.pow_distance {
        Some(d) => d
            .trim()
            .parse::<num_bigint::BigInt>()
            .map_err(|e| SandboxError::Scenario(format!("headers[{i}].powDistance: {e}")))?,
        None => num_bigint::BigInt::from(0),
    };
    let pk = |what: &str, v: &Option<String>| -> Result<[u8; 33], SandboxError> {
        if v.is_none() {
            let mut z = [0u8; 33];
            z[0] = 0x02;
            return Ok(z);
        }
        fixed::<33>(what, i, v)
    };
    Ok(ergo_sigma::evaluator::EvalHeader {
        id: fixed::<32>("id", i, &h.id)?,
        version: h.version.unwrap_or(0),
        parent_id: fixed::<32>("parentId", i, &h.parent_id)?,
        ad_proofs_root: fixed::<32>("adProofsRoot", i, &h.ad_proofs_root)?,
        state_root: fixed::<33>("stateRoot", i, &h.state_root)?,
        transactions_root: fixed::<32>("transactionsRoot", i, &h.transactions_root)?,
        timestamp: h.timestamp.unwrap_or(0),
        n_bits: h.n_bits.unwrap_or(0),
        height: h.height.unwrap_or(0),
        extension_root: fixed::<32>("extensionRoot", i, &h.extension_root)?,
        miner_pk: pk("minerPk", &h.miner_pk)?,
        pow_onetime_pk: pk("powOnetimePk", &h.pow_onetime_pk)?,
        pow_nonce: fixed::<8>("powNonce", i, &h.pow_nonce)?,
        pow_distance,
        votes: h.votes.unwrap_or([0u8; 3]),
        unparsed_bytes: Vec::new(),
    })
}
