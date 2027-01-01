# Contract records, version 1

Each TOML file fixes one family. The tables are a dictionary of type names.
Only a record is a message. Resolve types by exact name across these files.
Each record, tuple or sum definition splits on ASCII whitespace. Read
name:type pairs in written order, including across lines. Only empty sum
cases omit the colon and type. No field names appear in bytes.

* A record is a tuple. Prepend one field to the written fields, the exact ASCII
  record name followed by `@1`. A nested record keeps that field. A tuple in
  the tuple table has only the written fields, with no version of its own.
* A tuple starts with its u64 field count. For every field write the u64 byte
  length, then exactly those bytes. Write all fields even when empty.
* In a sum, number cases from zero in written order. Write the u32 tag, then
  an empty tuple for a bare case or a one-field tuple containing the named
  type for a case with a colon. A tuple payload therefore has its own count
  inside that one field. `?T` is the sum `Absent Present:T`.
* `*T` is a list in order, encoded as a tuple of elements. `+T` requires at
  least one. `%T` is a set in strictly increasing unsigned byte order of the
  encoded elements, excluding their enclosing length words.
* u32, u64, i64 and f64 are fixed width, little endian. Use two's complement
  for i64 and the exact finite binary64 bits for f64. bool is one byte, 0 or 1.
  false is the single byte 0. A digest is 32 raw bytes. A handle is an opaque
  16-byte identifier. A uuid is the 16 bytes in displayed hex order.
  bytes is raw, including empty. text is exact UTF-8 without normalization.
  A literal is the exact UTF-8 value in the literal table, spaces included.
* Reject any other spelling. Refuse unknown versions, tags, wrong counts,
  missing or extra fields, invalid widths, invalid scalars, truncated or
  trailing bytes and impossible lengths. Check counts against available
  bytes before allocation. Apply the enclosing byte and depth budgets.
  Comments marked Decode are additional local checks. Other semantic checks
  are required at admission, even on a cache hit.

## Identity and negotiation

The schema digest is BLAKE3-256 in derive-key mode, context
`w1 contracts/1 schema`. Hash the tuple of the exact bytes of this README,
then the family's TOML, then the TOMLs of all other families reached by type
references, once each in increasing ASCII filename order. File names are
not fields. See `digests.txt`. A changed schema needs a new negotiation.
No example or digest file is an input.

Use ClientHello and Features. Feature 10 adds a canonical record to Frame
as field 30 (bytes). Require it for these messages. Before sending worker
records, also agree JOBS and exchange WorkerOffer and WorkerAgreement.
Bootstrap those two with feature 10. Require exact versioned name and family
digest for each required record. An agreement is the intersection, never
an upgrade. Refuse a missing requirement or an unagreed record before use.
Legacy messages keep their own encodings, feature numbers and counters.

A reference by digest requires the complete immutable preimage of the named
kind under the producing lock. Object references use the blob object ID
unless a field names a specific existing identity, hash or object type.
Record IDs are external to their bytes. Never turn a digest, a presented
grant ID or a reported result into authority. Reopen and verify every binding.
Unknown codecs permit bounded inspection only. Keep old records readable.
No new encoding authorizes a write of a model identity.

For the two program identities use BLAKE3-256 in derive-key mode with the
contexts `w1 arithmetic/1` and `w1 program/1` respectively. Hash the tuple of
the corresponding schema digest and the complete versioned record bytes.
The Arithmetic hash is schedule_id. The Program hash is program_id.
Recompute the embedded schedule_id at admission before accepting Program. Changes to
placement or maps never enter Arithmetic. A program reference binds both
names. Neither hash includes its own result.

For each record test exact round trip, changed version, missing and extra
field, truncated length, excessive count and trailing byte. For each sum
reject an unknown tag and a wrong payload count. For each set reject
duplicates and descending entries. Exercise both arms of every option.
Never use an example, worker report or successful decode as a gate result.
