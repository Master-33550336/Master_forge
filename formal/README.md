# Shape and causality proofs

Run `cargo xtask lean` at the repository root with Lean 4.36.0 installed.
It builds the library and tests, checks proof bodies, and audits axioms.
The project uses Lean core only.

Import `ArchCalc` for the library. The tests build in a separate target.

- `shapeCertificate r d e` checks the symbolic input and output widths of
  the given shape tree. Its proof applies to every assignment of the variables.
- `causalCertificate a` proves that the output at each position depends only
  on inputs through that position for the given sequence map.
- Either check can return `none` for a true statement. Keep that question open.
  For example, a constant output can erase the effect of a future read.

The shape tree and sequence map are separate subjects. A proof covers the
exact term in its statement. Using it for an AIR design requires checking
the mapping to that design. For a finite runner, fix the start and output
projection and prove both length and stability under extension. State needs
its own proof. These results give no guarantee about float32 execution.

## Trusted library checks

In a clean, offline workspace with the pinned Lean build, the proof worker
requests these Lake commands under one deadline.

1. `lake build ArchCalc`
2. `lake env lean ProofAudit.lean`
3. `lake env leanchecker ArchCalc`

The audit checks the defining modules of the shape and causality theorems.
It follows dependencies of every library declaration and allows only
`propext`, `Classical.choice` and `Quot.sound`. The last command replays
the library modules in the kernel. These checks issue no proof receipt.
Keep outside proof submissions out of this workspace. They require the
isolated judge and a separate comparison with the trusted challenge.

## Loop proofs

Import `ArchCalc.Loops`. Supply the independently read source and target
rounds at the same loop head. Use the actual index limit, cells, incoming
versions, ordered visible events and complete reader joins on the release
order. A join position records completed work. A clock sample cannot
establish a join.

Use `fits` to check the round facts. Apply the matching theorem with a
proof of that check. The Boolean alone leaves the cut open.

- `headBounds` covers zero trips, the shorter last round and progress.
- `loopOrder` requires a sequence of independent swaps. Each swap needs a
  proof that it commutes on the full state, including faults and effects.
- `split` proves the inverse map on the guarded domain. Apply `lane` before
  any access. The index arithmetic uses naturals. Check machine arithmetic
  against the actual widths before use.
- `unroll` composes a block with any suffix and stops at the first stop.
- `bufferReuse` takes an initializer for every byte and a proof of capacity,
  alignment, live alias separation and writer exclusion on every path.

These lemmas concern the stated round. At a program cut the caller still
owes the connection to both programs, the entry relation, all path and
dependency checks, the step and exit proofs and the actual resource bounds.
Keep the expansion limit of 2²⁴ inner steps on either side until the
corresponding induction is checked. Extra cuts do not reset that count.
