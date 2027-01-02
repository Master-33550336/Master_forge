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

The input manifest contains the shard fields and the actual little-endian
test data in hex. Span offsets and lengths use elements. Raw ranges use
bytes. The four order records use counted tuples. External inputs such as
the manifest excerpt and test cuts are opaque fixture objects hashed by
`ids.fixture`. A test cut holds the stored cursor ID and update number.
These examples define no production cut or manifest encoding.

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
