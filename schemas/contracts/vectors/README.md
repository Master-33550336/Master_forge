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

### Campaign pin requests

For MakePinRequest, ShowPinRequest and InvalidatePinRequest, row 0 names
the same project and campaign. Rows 1 and 2 change project and campaign
respectively. Make rows 3, 4 and 5 change cell, expected_object and
expected_generation respectively. Each change gives a new `object_id`,
the blob ID of the complete versioned request. Match it to `Command.object`
and the project to `Command.project`. The 16 campaign bytes are in
little-endian order. Replies use the existing wire Pin.

For broker tests, start with cell 42 at generation 7 holding the blob
`current`. Make row 4 names the blob `prior`. Both are ASCII without a
newline. Use the required rights and a fresh request ID for each new
operation. Replay with the original request ID.

* Before creating the pin, try make rows 4 and 5 separately. A stale
  object or generation returns `Conflict`. Make row 0 requires Promote
  and Read. While the pin is valid, a replay returns the same pin even
  after the cell moves.
* Show requires Read and reports current validity. Show and invalidate
  row 2 return `NotFound` when that campaign is unknown.
* Invalidate requires Cancel and has no expected object or generation.
  It stops new work even if the cell has moved. It grants no read access.
  Apply invalidate row 0 twice as a replay and expect one effect and the
  same answer. Show now reports an invalid pin. Refuse `start_under` after
  invalidation. Replaying the stop cannot restore validity.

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

## policy-id.jsonl

`definition_hex` holds raw bytes captured from `Policy::definition()`.
The two checker examples in `tests/revisions.rs` are p@1 with flag f
and p@200 with continuous x and token outputs t and z. Use the raw bytes
with `schema_digest` to reproduce `policy_id` under `w1 policy/1`.
The generator checks both published digest lists before writing vectors.
