# Solver programs for macOS arm64

Paths are relative to each installed package. The digest covers the executable.

| Program | Version | Licence | SHA-256 |
| --- | --- | --- | --- |
| `bin/z3` | 5.5.0 | MIT | `f14c495a26147f522d49e0ee82f875163b36599d39ebbaa8e6559f669f0e56b0` |
| `bin/cvc5` | 1.4.2 | BSD | `74a9c8ab076ed0dbced2aef27de675846e4a8937e3f3d49125721f2d91bdcf4d` |

- z3 comes from the `z3-solver` 5.5.0.0 wheel. Its installed `RECORD` lists the 33,950,640-byte program.
- cvc5 comes from the non-GPL release archive `cvc5-macOS-arm64-static.zip` with SHA-256 `24397f7d022e755876ca836193d4c5f9c1d4326f0f6c01f7d7fc1ddd6bc5096c`.

Run each program in a fresh supervised process with SMT-LIB on standard input.
An installation alone gives no evidence about a query.
