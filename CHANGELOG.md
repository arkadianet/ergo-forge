# Changelog

## Unreleased — audit discovery workbench

- Fix: with `selfIndex`, a SELF input that lists its own `ergoTree` keeps it.
  Before, the evaluated tree replaced it, so `SELF.propositionBytes` and
  `INPUTS(selfIndex).propositionBytes` returned a probe's compiled tree instead
  of the real box script. The evaluated tree is now only the fallback for a
  SELF input without `ergoTree`; `selfBox` is unchanged.
- `ergo-es lock` and `verify-lock` honour an explicit `--tree-version N`: the
  tree header is exactly vN, with the size flag, for any script. Without the
  flag nothing changes (v0 unless a v6 method needs v3). Library:
  `lockfile::HeaderVersion`, `create_with_header` and
  `verify_lock_with_header`; compiling is unchanged. A lock made before with
  an explicit `--tree-version` holds the v0 header of a script without a v6
  method, so `verify-lock --tree-version N` now reports it as drift: lock it
  again. An explicit version above 3 is refused.

- Added availability-only audit coverage and bounded spender-controlled flow
  review obligations to the checklist surface. Coverage availability is read
  from the audit registry, so a name no registered lint runs is reported as
  unregistered; `ran` records that the registered lint executed over the
  recovered tree, not that its own analysis bound was exhaustive.
- Added bounded `author-property:v1` templates that re-enter the existing
  declaration parser.
- Added deterministic multi-step adversary search with carry-forward drafts,
  delta-debug shrinking, caps, truncation and synthetic provenance.
- Added an honest holdout namespace and a strictly weaker shadow consistency
  model; neither grants node acceptance or discovery credit.
- Added `ergo-es adversary`, `ergo-es property-template`,
  `ergo-es shadow-check` and `POST /api/v2/adversary`.
- Added an optional `emission` premise to enabled `networkRules` in full-node validation
  requests: the monetary schedule, emission NFT and emission tree the node needs to check how
  a spend of the emission box allocates the emission NFT and the re-emission token (rule 123).
  Requests without it are unchanged, keep their fingerprints, and still do not run that check.
  See `docs/reports/emission-constants.md`.

- Restored source-level audit coverage of the eleven bundled Dexy/Phoenix
  sources the node-pin typer rejects, by pinning the trees the old compiler
  (node a203cc02, forge `211c5b5`) made from them
  (`docs/reports/historical-trees.md`). They are neither deployed bytes nor
  current-compiler output, and have no compile map, so findings carry no source
  positions. The decompile round trips (7 byte-identical, 4 differing), the
  Phoenix bank match and both near-miss checks are asserted again. A new record
  under `docs/reports/2026-10-21-historical-sweep/` restores 76 findings and 4
  reviewed sites, labelled `historical-compile`; `audit_sweep` takes
  `--tree-rows` to audit recorded trees. The batch-2 and batch-7 sweeps are
  unchanged.

## 0.5.0 — prepared, unreleased

This release collects roadmap v2 batches 0–11. Cutting `v0.5.0` after merge is
the maintainer's action; this preparation does not publish binaries or a container.

| Batch | Units | What a user gets |
|---|---|---|
| 0 | W00, S00 | The playground roadmap and an attack-vector catalogue with examples and explicit manual checks. |
| 1 | W01 | Attacker controls in Play and the guided USE drain walkthrough, with synthetic results. |
| 2 | S02 | Four new static lints, mutant/control pairs and a recorded deployed-contract sweep. |
| 3 | S01, W06 | A provenance-labelled checklist in Write and Read, plus anchored observations of what a contract does not check. |
| 4 | I01, I02 | Exact/template deployment comparison and contract lockfiles for project exports and CI drift checks. |
| 5 | W02, W03 | Export Play drafts as CLI tests/scenarios and share capped Play chains and suites offline. |
| 6 | W04 | Cost per source span and expression explanations in Write. |
| 7 | S04, I04 | Immobilisation probes, a static storage-rent explanation and upgrade-hook review observations. |
| 8 | I03 | Watch protocol NFTs for script and upgrade-hook changes, with fixture-backed checks. |
| 9 | W05, S05 | Pool-bound swap and successor-locked vault recipes with caught mutants; incident scaffolds with expectations left to the author. |
| 10 | X01, X02, X03 | Engine remeasurement, release 0.5.0 preparation, a cached node corpus checkout and parallel cost-trace CI. |
| 11 | S03 | The drain hunt's two-instance family: one derived second instance per protected box, inside the same probe cap, gated by the class-11 counterexample/control pair. |

Engine pin: `9468043396e5daa2828211bcff4234bc70fae4f0` →
`016533194f94ad95b1a87df70bb9bfce493922e2`. Seed exact round-trips rose
from 74/87 to 79/92; mainnet stayed 270/279. All nine P03 vectors retained
their outcomes; no previously exact seed or mainnet row was lost. The compiler, reducer
and validator continue to share one Cargo pin. See `docs/reports/batch-10/` for
the measured revision pair and exact per-corpus outcomes.

The pin then moved again, `016533194f94ad95b1a87df70bb9bfce493922e2` →
`a203cc02f585bcbe13c743aee008222b208f3c82` (node 0.8.0). Seed and mainnet stayed
79/92 and 270/279, row for row, and all nine P03 vectors kept their outcomes. Four
recorded block costs move with the node's Scala-parity cost fixes: the P03
storage-rent acceptance, two M05 stop executions and the USE incident's preceding
transactions. The records stay as they were; the tests correct each cost by key to
the value the Scala 6.0.6 node charges. Two `registry` example scenarios now expect the
error the Scala node raises for a refused insert on a pre-v3 tree. See
`docs/reports/node-pin-a203cc02.md`.

The pin then moved to `55229e0040b83b57521334030fe2842e85d43422` (node 0.13.1, Rust
1.99). Seed and mainnet stayed 79/92 and 270/279, tree for tree, and the external
compiled fixtures are unchanged. Every changed expectation is a move to what the Scala
6.0.8 node (sigma-state 6.0.7) does: its typer rejects eleven bundled Dexy/Phoenix
sources, so they no longer compile and the deployed-contract sweeps record nine of them
as compile failures (their findings withdrawn, not reclassified); one node vector with
an overlong input count is accepted; a Boolean-rooted tree is refused (rule 1001); and
the USE incident's derived `maxTokensPerBox` is 255. Forge does not check the node's
emission-box allocation rule, for want of the emission constants. See
`docs/reports/node-pin-55229e00.md`.

Forge's tree readers (`inspect::parse_tree`, `parse_tree_complete`, `tree_report` and
`ergo-es tree`) now refuse a tree with no size bit whose root is not a SigmaProp, as both
nodes do when they deserialize a box (rule 1001). A tree with a size bit is still kept as
an unparsed soft-fork tree, which both nodes refuse only when it is spent. Evaluating such
a size-less tree is now an input error, not an `error` verdict. See
`docs/reports/parse-tree-rule-1001.md`.

The existing test action downloads the matching `ergo-es` asset from a named
tag or the latest release. The 0.5.0 source includes `verify-lock`, satisfying
its lockfile compatibility probe once `v0.5.0` becomes the latest release.

## 0.4.1 — 2026-09-07

Tag `v0.4.1` points to `2a3726251c80ed40a57963681ade15f5bcb59769`:
“feat(cli): --json for eval and test; docs/scenario-format.md, the stable v1
contract for a second reducer” (#58). This is the only commit after `v0.4.0`.
The tagged workspace still declared crate version 0.3.0.

## 0.4.0 — 2026-09-07

Tag `v0.4.0` points to `ce15a9ba57763f60838b49c67f6e1a14f72617af`:
“feat(sandbox): every input carries its own context extension” (#56).
The history since `v0.3.0` also added Play, plain-word contract descriptions,
walkthroughs, source values after evaluation and the method sweep, with UI
and tree-version fixes (#47–#55). The tagged workspace still declared 0.3.0.

## 0.3.0 — 2026-09-05

Tag `v0.3.0` points to `4e3af4de9db0111deb105ee76ba6ac185c8c9deb`,
“chore(release): 0.3.0” (#46). Its annotated tag describes the rule composer,
16 recipes, independently tested protocol examples, spending and multiparty
proofs, AVL+ support and a node pin at `8e2eb13`. The release commit updated
the workspace version, lockfile, action example and README.
