# Independent order examples

Run `python3 -I generate.py` here to write the JSONL file. Run
`python3 -I check.py` to verify it. Use Python 3.11 or later on a system
with fork, a C compiler and the locked blake3 crate already cached.
The check remaps temporary shard files after abrupt exits of its own test
processes. It does not run the production stream.

Each line gives one case and world size. Read `inputs.chain` in order.
Each segment gives the remaining proposed stages, with weights in local
name order. The component numbers are global. Each name selects a table
of indices into the same population. A null window means whole records.
The collision case replaces all shuffle digests with equal bytes.

## Replaying the inputs

`inputs.manifests` contains complete DataManifest records in frozen order.
`manifest_ids` and `manifest_specs` give the corresponding blob IDs in that
order. The program's manifest set is sorted separately. Raw Numeric has
a fixed shape, so each change in record length starts a new manifest.
The global record index continues across manifests. The occurrence ordinal
starts at zero within each source.

`inputs.blobs` maps unprefixed hex IDs to exact hex bytes for the manifests,
recipes, evidence, sources, shards, population, tables and component tuples.
Remove the `0x` prefix from typed contract references for lookup.
`inputs.families` records the schema digests. Use `population_id`
for the bare population list. Each component's `identity` names the bare
pair of population ID and table ID. Shard offsets and lengths use tokens.
Raw ranges use bytes. The two bad span cases retain the malformed manifest
bytes. Test cuts still use opaque fixture bytes containing the stored
cursor ID and update number.

## Expected results

For admitted plans, `expected.positions` covers the full plan from zero.
Each position gives its rank, component, pass and slot before delivery,
eligible index, logical record and window, mask, real target positions
and delivered bytes. `by_rank` includes empty ranks. `exact_end` describes
the separate token admission check, including reuse of the current state.

Cursors give the prefix after each batch. Only entries with a `cut` are
committed. Their boundary names the previous cut or zero. A restart drops
prefetch and starts the suffix at the committed global position.
Lock comparisons use the named peer in the same world. A null refusal
means the lock held. Refusal names describe the failing check in this
fixture. Invalid plans stop before any unavailable fields are built.

The check collects every broken rule in each refusal and requires exactly
the named one. It reconstructs earlier cuts from the ticket walk. In the
admission cases, `stored` contains the cursor under test and `candidate`
is its copy. Both carry the recomputed ID and cut. Check the predecessor
against the preceding cut in the run. In `cut_reference` that is the cut
at update 2, also named by the second segment. In `cursor_chain` the
proposed segment differs from the approved one in `blobs`.
