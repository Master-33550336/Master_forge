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

## recipe-admission.jsonl

Run only the named `check` on `inputs`. Compare its `disposition` and the
details in `expected`. Fields ending in `_hex` are exact bytes in plain hex.
Use the record names in the tables for decoding. In particular the table
name QuarantineShard carries the version string Quarantine@1.

* `pair` tests framing, transform and ordered schema together. A null
  transform means none. Empty Fields, a duplicate occurrence and invalid
  Purpose pairs already fail decoding in negative.jsonl.
* `sources` checks uniqueness by revision and split. `order` checks coverage
  against the one source and framed count given. Positions may be reordered.
* `manifest` compares only the seven shared inputs. The tolerance comparison
  distinguishes 0/1 from 0/2. Other references are opaque for this check.
* `tolerance` assumes all other publication conditions hold. Compare
  `left` (quarantined times denominator) with `right` (numerator times
  framed) as exact unsigned 128-bit integers. Preserve the JSON integers.
* `metadata` uses a fields/1 record with line and note. Color is external.
  Compare the plain BLAKE3 duplicate key and the manifest blob ID before
  and after each edit. Check that the manifest names the DuplicateKeys
  bytes. Blob IDs hash the length-prefixed tag `mf-object/1 blob` and
  length-prefixed bytes, with u64 little-endian lengths and no tuple count.
* `decoded` checks an already decoded numeric/1 row against OrderedSchema.
  Each `f64_bits` word is written most significant digit first. The source
  examples store the words in little-endian order. Two exact halfway
  decimals round in opposite directions. Negative zero keeps its sign.
* `source` uses synthetic data rows. A refused header stops the whole source.
  Otherwise compare completeness, each row's disposition and half-open
  byte span, normalized bytes when decoded, skipped ordinals, SuppliedOrder,
  DuplicateKeys, ValidationReport and any Quarantine shard. `content` is
  the blob ID of all source bytes, including any header. Complete describes
  framing only. A CSV row short of its header is quarantined. Eleven cells
  under eleven names decode and are rejected against shape [12].

## shard-admission.jsonl

Run the named `check` on `inputs`. Compare `disposition` and `expected`.
Hex byte strings use plain hex. Blob IDs here include the `0x` prefix.
The manifest IDs are opaque fixtures. These checks do not admit manifests.

* `population` encodes the given entries in order, including an empty
  list for encoding only. `whole_records` instead checks a population
  against the supplied order and dispositions for one manifest.
* `table` checks a bare index list against the population size and weight.
  Its ID describes the exact input bytes even for a refusal. Compare
  numeric indices, preserving all 64 bits.
* `component` gives all three bare preimages and their blob IDs. Compare
  the two variants with component_base. One changes only a start in an
  unselected entry, the other only the second eligible index.
* `decode` rejects malformed bare objects of the given contract type.
* `parquet` uses accepted text rows in source order. Cut the normalized
  bytes at the supplied span lengths per shard. Each group pairs its
  `fragment_hex` array with its spans in order. An empty string is a
  present empty value. `validate_spans` checks a proposed result against
  the accepted records. Neither check compares Parquet file bytes.
* `groups` describes one text row in one shard. Repeat the given fragment
  `repeat` times, append the last fragment once, then the raw delimiter.
  Each fragment is one span. For each group compare its count and first
  and last spans. Interior spans keep the first span's occurrence, raw
  range and length, advancing both offsets by that length on each row.
* `tokens` packs the given token rows in little-endian order. Assign
  zero-based ordinals in the same revision and split as the text rows.
  `token_count` checks only the payload byte count against the encoded
  shard's elements and word width, including multiplication overflow.

## shard-plan-admission.jsonl

Run only the named check. Compare the result with `disposition`. A named
error means refusal. Hex fields hold the complete bytes of the named type.
The recipe examples above still vary the same seven inputs. Their eighth
shared input, ShardPlan, is equal there and tested separately here.

* `profile` names a changed ParquetProfile row in negative.jsonl. Hash
  its bytes as a blob. Only that ID changes in the Parquet plan. Reading
  the plan must fail with WrongParquetProfile.
* `bare_shard` checks the Shard tuple alone. Its empty list of spans
  can be encoded. A manifest with that shard fails with ShardWithoutSpans.
* `shard_plan` gives ManifestSpec, DataManifest, OrderedSchema and the
  accepted rows in supplied order. Read both records, including their plans
  and the manifest cuts. At admission compare the plans first, then check
  the schema and rows. `expected.stage` says where the check ends. Only
  one profile ID is valid for Parquet, so a profile-only change fails
  during decoding. The limit and representation can differ between two
  valid plans even when the actual cuts are the same.
* Measure row lengths and offsets in tokens for U16 and U32, in normalized
  bytes for Parquet. Raw ranges use source bytes. An empty row has one span
  even when it starts a new shard. The source, stored shards and other
  external objects have opaque IDs here. These cases test the metadata
  only and do not authorize publication.
