# Contract byte vectors

Run `python3 -I -B tools/contract-vectors/generate.py` from the repository root.
Use `--write` to replace the JSON Lines files after a schema change.
This needs Python 3.11+, a C compiler and the locked blake3 crate in the
Cargo cache. It fetches nothing and calls no product code.

## positive.jsonl and negative.jsonl

Each row names its `record` and has a unique `id`. Decode `hex` as one
complete record. Positive rows must decode to `value` and encode back to
the same bytes. Objects use field names. The version field is implicit.
A sum is an array with a case name and its payload if any. An option is
null or its value. Lists and sets are arrays. Raw bytes, handles, UUIDs
and digests in values have a `0x` prefix. Preserve exact integers and the
sign of floating-point zero.

Arithmetic rows give `schedule_id` and Program rows give `program_id` in
plain hex. Each embedded Arithmetic has a matching standalone row. The
last two Program rows change only placement or maps from the first row.

ComparisonRequest rows give the blob `object_id` in plain hex. Hash the
complete record as specified in `comparison.toml`. Against row 0, rows 1
through 6 change only candidate, reference, policy, generator_version,
seed and cases respectively. The program references match Program rows.
The policy bytes come from `policy-id.jsonl`. Row 6 crosses 255 to 256 in
both case and repeat. Compare these as numbers and population keys as
UTF-8 bytes. Preserve the order of bounds and categories.
`ComparisonRequest.ComparisonRequest.version` changes only the record name
to `ComparisonRequest@2` and must fail with reason `version`.

Reject every negative row. Its `source` names the positive row before
mutation. The `path` locates the changed part and `reason` describes the
expected failure. Readers need no particular diagnostic wording.

The reader checks framing, coverage, scalars and local Decode rules.
Opaque fields use synthetic data. Decode alone establishes no authority.

## delivery-admission.jsonl

For each `case`, decode both `baseline_hex` and `mutated_hex` as `record`.
Only `field` changes. Check `disposition` at admission with the baseline
binding and the following fixture state. The generator checks the bytes
and the single change. It does not run a dispatcher or recipient.

* The six `change_*` cases compare with a verified baseline event. Record
  the difference and withhold the response. For `same_id_other_bytes`
  the recipient has already applied the baseline occurrence.
* The dispatcher and recipient are pinned. For `comparison_query` the
  replacement dispatcher names the comparison execution. The operation
  is a live query. For `comparison_dispatch` it is a publish request.
* Fence and lease 1 have expired. Fence and lease 2 are current. The
  next contiguous position is 1. A gap cannot advance the continuation.
* Recovery references stand for fixture objects. The changed evidence
  points only to a worker report. The changed settlement has no final
  settlement behind it. In `retry_new_draw` the replacement keys point
  to the state after another draw. Keep unresolved work pending.

## rust-template.jsonl

Run `python3 -I -B tools/contract-vectors/rust_template.py` to check this
file separately. Add `--write` to regenerate it. The check recomputes the
grammar digest and support pin, checks the summaries and counts coverage.
These are parse expectations only. They confer no authority to run code.

Each `name` identifies one case. Use the UTF-8 bytes of `source` as lib.rs
with the exact grammar version, schema digest, package fields and pinned
support.rs. Apply only the overrides in `package`. Additional files are
empty. For `support_patch`, replace byte `before` at zero-based `offset`
with `after`. The resulting SHA-256 must equal `sha256`. Keep the original
pin for the comparison.

`disposition` is `accepted` or a name from the reject table. Only accepted
rows have a non-null `summary`. Parameter types in `params` start at v0.
`types` and `values` are the two result tuples. Each `body` row gives the
production followed by its operands in source order. A call is
`[callee, arguments, required_try]`. The last value says whether the call
ends in `?`. A loop gives its slot, start and bound. `else` switches arms
and `end` closes a block, loop or branch.

* `W_mul32` covers form 0. Form 1 expands a multiply and add with a carry.
  Form 2 squares matching flat elements of a vector. Form 3 checks for a
  nonempty vector and emits once with a one-element view at offset zero
  and its input length converted to i32.
* For the standalone read and write cases use a one-element slice and
  index zero. In `foreign_call`, getpid names a foreign C function.

## policy-id.jsonl

`definition_hex` holds raw bytes captured from `Policy::definition()`.
The two checker examples in `tests/revisions.rs` are p@1 with flag f
and p@200 with continuous x and token outputs t and z. Use the raw bytes
with `schema_digest` to reproduce `policy_id` under `w1 policy/1`.
The generator checks both published digest lists before writing vectors.
