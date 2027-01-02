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
