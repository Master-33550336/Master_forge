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

## adoption-admission.jsonl

Run the named `check` on `inputs`. Compare `disposition` and the fields in
`expected`. Fields ending in `_hex` are bytes in plain hex. IDs start with
`0x`. Hash the length-prefixed tag `mf-object/1 blob` and length-prefixed
record bytes with plain BLAKE3. Lengths are u64 little endian, with no
tuple count. PreviewRecord and ConsentRecord have wire names Preview@1
and Consent@1. The Preview and Consent tuples keep their original bytes.

* `directory` supplies synthetic observations from the daemon. Assume a
  verified peer and session unless stated otherwise. For a retained
  handle compare the fresh ID with `retained_id`. Neither the handle
  kind nor the observations come from a client record.
* `binding` starts with the same live, approved scope as `unchanged`.
  Decode `live_directory_hex` as DirectoryGrant and `identity_hex` as
  DirectoryIdentity. Check the standalone preview and consent, approval
  ID and Binding in the order in the adoption schema. The manifest is
  the one in `exact_file`. Only `changed` differs from the baseline.
  The two expected IDs are recomputed from the supplied records.
* `create` uses a new preview and explicit approval of the supplied
  consent. Check the create flag before writing anything.
* `manifest` supplies the entire file. The accepted export equals the
  input byte for byte. On refusal offer read-only recovery. Never adopt,
  export a prefix or rewrite the file.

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
