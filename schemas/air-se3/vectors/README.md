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
| graphs | Compare ordered root, view and storage ID. Use the stated context. When present, `expected` and `phase` give the exchange refusal. The two strict passthrough children need their switch context. Long chains have a construction recipe in place of a large exchange. |
| definition-tests | Build the definition directly for each case. The `source` file and `id` identify its fixture. |
| objects, revisions | Look up objects by ID. Load only the indicated closure for each case. Follow a revision's manifest through its record and attachments. Never treat the whole pool as one proof list. |
| boundary | Compare signature and State bytes without adding a hash or strict port. |
| cuts, layouts | Compute one-based inclusive page ends from deciding bytes. Load the packed bytes and compare logical bytes and both digests. |
| refusals | Check the first error. Use the supplied bytes or object ID, or start at the named stage. Cycles start at the graph check after digest validation. |
| J-pending | Proposals for integration only. Each has status `not yet validated`. Keep them out of evidence and pass counts until independently settled. |
| pairs | Compare the stated digest domain, even when a mutation makes the preimage inadmissible. For a type outside the identity domains the plain checksum tests only its bytes. External metadata is supplied separately on the same graph. |
| scenarios | Run each specified admission, retry, control, length or fault case. Each reader sequence shares one reader. Match requests to retries by root. Each fresh answer also applies in isolation. G2-1 through G2-12 use fixture operations where version 1 has no fresh producer. |

## Depth and registration

Region depth counts calls from a root at level zero (§10.5). The passing
chain has 64 calls and a leaf. Constraint depth includes dimensions (§13.4).
The final `divisible` and its `length` count as two, so 62 enclosing
`conditioned` values reach the limit of 64.

Registration uses the meaning digest (§1.1). Phase 4 checks definitions
before phase 5 checks each operation at its use (§13.1). The exchanges for
`unapproved-promise`, `key-right`, `scan-observes` and `while-observes`
each use an unregistered definition. All four fail with
`Unsupported/operation` before rights or observation can be tested.

For `definition-tests.jsonl`, look up the same ID in `<source>.jsonl`.
Build the definition in test code and call the usual rights or observer
functions directly. Leave the registry unchanged. Only these separate
tests expect inspection to succeed with empty rights or the observer
programs to pass.

## Refusal replay

Of the 180 refusal rows, 36 have two faults. Each double gives `controls`
as a list of two distinct string IDs in fault order. Run each ID on its
own, then run the double. A control must have one fault. The double
must have both in order, with the first answer and then `also`. Check
the failing fields too, even when the two answers have the same name.
For example, an invalid role and a forbidden name can give the same error.

Before writing, the generator runs the replay in `audit_doubles.py` on the
serialized JSON Lines. The replay selects answers directly from the frozen
TOML tables, independently of the generator's condition lookup. It checks
every double, its controls and every staged row.
It reconstructs the supported exchange and State records with the second
writer. Other plain singles are inputs for reader tests, outside this replay.

The 39 rows with a `stage` include doubles and controls. Each starts at
its named boundary and requires an ordered `defects` list. These cover
packed layouts, graph edges, auxiliary kinds, definition result counts
and 10 structured `input` rows. The latter cover submitted writer checks
and child bindings [X, N] for `within(X, 3..N)`, where null means X is open.
The replay rejects unsupported input shapes.

## Pending cases

`J-pending.jsonl` holds 456 rows, including 162 doubles. It contains 372
structured inputs, eight more submissions or recipes and 76 stored record
or manifest cases. The manifest covers this file for integrity only. The
proposals retain the original input under `case`. Run `generator` from the
repository root with the built-in `seed` and look up `id` to reproduce it.
Resolve controls in the same file and stored object IDs in `objects.jsonl`.
The oversized envelope uses zero padding up to the indicated length.

`expected` lists each proposed name, reason, phase and TOML source in
order. A null phase denotes the storage order in section 15. `readme`
gives line references within the schemas directory. `section` groups each
case once by its primary rule. The tests check the packaging and retain
partial diagnostics for these inputs. They do not establish the answers.

For these proposed local checks, length numbers 0, 1 and 2 are open, 3
is fresh and 7 is undeclared. Constraint sets use canonical byte order.
The two-slot setting fixture checks slot order. The one-slot case uses
`extent`. A zero sliced count in `map` cannot exceed the input count, so
its other fault is a missing stacked axis. For `scan`, excess carries can
coexist with zero sequences. The producer of row operand 0 accepts bf16
with an f32 floor before the row checks its restricted float domain. A
conditioned case checks an empty premise even when the outer equality holds.

## Reading the other fields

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

For rule limits, each entry in `refusals` on a limit row is a separate
check of the same number at the given site. For `rule_items`, distinguish
an encoded count from a generated list or shape. Row step 5 covers lists
made to determine arity. Step 11 covers the rule and any reduction.
The three expansion counters apply at step 11 after constraints. Their
`hex` values are isolated u64 test inputs. No counter is stored in a record.
Test the byte limit even one byte over, as in section 13.4.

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

## Definition proofs

The `proof` family in scenarios uses sections 6.6.1 and 13.1. Each `id`
names an independent input. Start at the check in `test`. An `accept`
means only that this check continues. A row starts at the indicated
`step`, bypassing earlier steps. In particular the three rows for
`mf.test/limited@1` use the fixture in examples-v1.txt directly. Its
full definition exhausts the trial proof limit. It is never registered.

Use `base` to select a published definition or worked fixture. Apply only
the named changes. For weight rows the operand and declared arrays are
shapes in port order. Use the first admitted type of each variable.
Settings follow signature order. The two `products` are mathematical
values for comparison. Stop at the first that does not fit.

Use `expr` at the named site, or the supplied expression fields together.
Expression trees use the schema's tuple and sum notation. Each slot starts
at zero. Inputs are required. A setting triple gives dtype, low and high,
or a concrete u64 number or numbers list for an isolated read. Each
Boolean or length name gives one setting in order. A fixed assignment,
witness or replay follows that order, with 0 for false and 1 for true.
For views, a single extent and step describe one digit. A number in a
shape, extent or step stands for that literal. Where a rule case gives
bounds, start with those intervals. An excluded assignment closes the
case and supplies no witness. A run fault is separate from admission.

For an ordered pair, resolve both IDs in the same family and submit both
defects in order. For ordered lets, use each referenced expression with
the settings of the pair. A `subject` refers to the input of another
scenario. At an isolated meter, measure that subject once to its stated
event, then start with the indicated number of events remaining.
`start` is the number already charged. A local stop has no format answer.
Tree sizes describe the full traversal without the cap. Stop at the cap
during admission. Limit rows for `proof_steps` check the inclusive trial
limit separately from the three expansion counters.

Compare first error and place across readers and the writer, with a
cold or verified cache, without a solver and with an external witness.
A changed or corrupt cache entry must reproduce the cold result, event
prefix, identity and bytes. No cache entry or witness is exchanged.
