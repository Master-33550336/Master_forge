# Independent air-se/3 test vectors

These fixtures exercise the language and packing 05. They grant no rights and enable no writes.
Use the rules in the parent README and in the air-storage README. The corpus manifest is a test
index. Typed design manifests are objects in the corpus.

## Replay

Run from the repository root.

```sh
python3 tools/air-se3-vectors/check.py
python3 tools/air-se3-vectors/audit_doubles.py
python3 -m unittest discover -s tools/air-se3-vectors
python3 tools/air-se3-vectors/generate.py
```

The first command needs only Python 3.9 or newer. It checks the exact set of JSON Lines files,
counts and SHA-256 digests. The other commands need Python 3.11 or newer on a Unix host with a C
compiler and the locked BLAKE3 crate already in the local Cargo cache. They fetch nothing.
Use `generate.py --write` only to rebuild the fixtures after reviewing a change.

Python gives us exact integers, binary packing, TOML and JSON with no package install. The writer
constructs length-prefixed fields bottom up. A separate writer parses the field descriptions again,
reserves space and writes lengths back with struct. Both must agree. Hashing uses the portable C
source of the workspace's locked BLAKE3 via ctypes. Neither writer calls the product.

The tests compare the schema digests, primitive and weight meanings, both worked roots, views,
exchanges and stored IDs with the published examples. They also check table reachability, read back
stored field boundaries and check that the manifest rejects altered data. Admission and execution
answers are expectations for an independent reader. Running these commands alone cannot establish
that a reader implements them.

## Reading a row

Each line is one JSON object. Keep integers exact. A tuple is an array in field order. A sum
or enum starts with its case name in that array. Options are null or the present value. Within
typed inputs, byte strings and digests use `0x`. The fields `hex`, `exchange`, object IDs and
checksums use bare hex. The words `name` and `reason` are separate in refusals. A slash in a
short answer separates these two parts.

| Files | How to use them |
|---|---|
| constructors, generated | Compare the typed value with its exact bytes. A constructor can be well formed outside any admitted program. |
| widths, elements, floors, roles | Compare endpoints, longer spellings, signed zeros, NaN payloads, all float floor pairs and the nine shared-length axis role pairs. |
| counts, limits | Exercise the stated count or numeric bound in isolation. For a language list repeat the length-prefixed item after the count. Sets give a sorted recipe instead. A count above the cap needs no allocation. Other limits and admission rules still apply. |
| depth | Decode nested values at depths 64 and 65. Only the region cases ask for full exchange admission. |
| structure, stored-fields | Delete, add, repeat or swap fields. A swap can produce a different legal value. A nullary case has no field to delete or repeat. A single field has no neighbour to swap. The sole guard tag has an unknown-tag test. |
| meanings, bodies, opaque | Rebuild all primitives and five weight definitions, including their body exchanges. Opaque worker code is synthetic and unregistered. Its dependency order is checked separately. |
| graphs | Compare ordered root, view and storage ID. Use the stated context. The two strict passthrough children need their switch context. Long chains have a construction recipe in place of a large exchange. |
| objects, revisions | Look up objects by ID. Load only the indicated closure for each case. Follow a revision's manifest through its record and attachments. Never treat the whole pool as one proof list. |
| boundary | Compare signature and State bytes without adding a hash or strict port. |
| cuts, layouts | Compute one-based inclusive page ends from deciding bytes. Load the packed bytes and compare logical bytes and both digests. |
| refusals | Check the first error. `also` identifies a later fault. Use the bytes or the named stored object when supplied. Otherwise submit the specified design or inject both defects at the named check. Cycles start at the graph check after digest validation. The oversized envelope uses zero padding up to the indicated length. |
| pairs | Compare the stated digest domain, even when a mutation makes the preimage inadmissible. For a type outside the identity domains the plain checksum tests only its bytes. External metadata is supplied separately on the same graph. |
| scenarios | Run each specified admission, retry, control, length or fault case. Each reader sequence shares one reader. Match requests to retries by root. Each fresh answer also applies in isolation. G2-1 through G2-12 use fixture operations where version 1 has no fresh producer. |

For a refusal with two faults, run the two single-fault IDs in `controls` separately.
Their answers must match the first refusal and `also` in order. A staged case supplies
inputs at the stated check, with the other checks passing. A pair of identical error
names can still distinguish the location of the first failure. Compare locations too.
Use the staged `input` at the named check boundary. The `defects` list gives the
failing locations in order. A local comparison supplies only the fields inspected
at that boundary. Constraint sets use canonical byte order. Length numbers 0, 1
and 2 are open, 3 is fresh, and 7 is undeclared. The two-slot setting fixture
checks slot order. The one-slot case uses `extent`. A zero sliced count in `map`
cannot exceed the input count, so its other fault is a missing stacked axis.
For `scan`, excess carries can coexist with zero sequences.

The generator runs the same independent replay as `audit_doubles.py` before
writing. The replay reads the inputs without using the generator's decisions.
It checks the first refusal of each input, then uses the full trace to require
one error per control and both errors in order in the double. It also compares
the locations of staged errors.

The replay accepts only the fixture shapes here. It uses the second writer to
check complete State and exchange preimages. For packing 05 it checks each
object ID in a depth-first walk, including dependencies. It compares the decoded
fields to the worked record pinned by the schema, or rebuilds the one-parameter
passthrough. An unsupported variation fails the audit. A staged input starts at
its declared boundary and supplies no earlier bytes.

Row operand 0 has a restricted float domain. Its producer accepts a bf16 value
with an f32 floor before the row rejects the element. At child entry, bindings
are [X, N] for `within(X, 3..N)`. Null means X is open. A separate conditioned
case checks an empty premise even when the outer equality holds.

The generator selects each refusal by its condition in the schema's `when` field.
Definition sources are checked across all lengths for absent sources before any
multiple sources. The two source-order exchanges exercise both [0,2] and [2,0].
At a use, an unbound body length and a range made empty by substitution belong
to the region phase. A fresh export from a branch or loop and an already empty
range in a signature belong to the definition phase.

Signature port checks run during definition admission. The unit error in
`signature-unit-before-type` is on the operand. The forbidden type is on the
result. For `definition-count-*`, submit the given repeat rule and literal
emit count at registration. Row split cases separately check the actual numbers
of results at a use.

A storage reader can reach a language refusal during reconstruction. Its `schema`
identifies the expected answer. For scenarios, `phases` gives the phase per answer field.

Storage counts test the named upper bound alone. The parameter head and the sum
across leaves use the port limit. Parameter leaves use the row cut limit. A dictionary
can have no more entries than uses, including all result ports on a page. The size
limit on a whole object can bind earlier. For the object size cases repeat the given
byte and test only the size guard. Zero length and size within budget imply no other
checks passed. Gaps and expanded parameter totals have no count prefix of their own.
Packed shape uses the rank of the logical tensor. Learning links and site children
have no writable records in this version.

Split scenarios distinguish the requested repeat count from the declared result list.
Check the list limit before matching the count. Submit the row before dropping dead
code or selecting an arm. For an independent node, replace the null field by `prefix`
followed by `declared` copies of `repeat`, then frame the six fields as a tuple.
For small cases compare the result to `hex`. A zero-result case checks the row
before any use of a result. The stored wrapper in retries calls the same child that
the direct request checks. Its second yield declares f64 for an i32 cast result.
The passing wrapper keeps both yields i32.

For stored refusals use the given objects list, then apply any ID-to-bytes replacement without
rehashing. Other changes already have new ancestor IDs. The entry point is the stated stored
record or manifest. For chain(R,S), row zero adds x to x on f32[4]. Later row i adds its
predecessor to x, substituting row zero for x when i is a multiple of three through 3S.
Only the last row is yielded.

The generated set uses Python Random with the seed and count in the manifest. Shuffle the
constructor list in place at the start of each pass. The generator records the first 100 values
in full. Hash the concatenation, in generation order, of language tuples of two byte fields
containing the UTF-8 type name and the encoded value. This digest uses plain BLAKE3.
