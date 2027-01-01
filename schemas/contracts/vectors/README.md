# Contract byte vectors

Run `python3 -B tools/contract-vectors/generate.py` from the repository root.
Use `--write` to replace the two JSON Lines files after a schema change.
This needs Python 3.11+, a C compiler and the locked blake3 crate in the
Cargo cache. It fetches nothing and calls no product code.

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

Reject every negative row. Its `source` names the positive row before
mutation. The `path` locates the changed part and `reason` describes the
expected failure. Readers need no particular diagnostic wording.

The generator checks all family digests against the parent directory's
`digests.txt`. A separate reader checks framing, coverage, scalar and local
Decode rules. These examples test bytes only. Opaque fields use synthetic
data. Admission, authority, execution and proofs require separate checks.
