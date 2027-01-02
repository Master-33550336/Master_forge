# AIR conformance replay

Use the frozen [vectors](../../schemas/air-se3/vectors/README.md) with the
reader, the stored record implementation and the reference worker. The
generators use the vector tools for independent encodings. They require
Python 3.11 or newer, a Unix host, a C compiler and the locked BLAKE3
source in the Cargo cache. Keep assertions enabled.

From the repository root, build the examples and obtain the test executables.
Use the same checkout and profile for all of them. The example below uses
the default target folder. The build scripts can also use CARGO_TARGET_DIR.

```sh
cargo build --release --locked --offline -p mf-air --example air_replay
cargo build --release --locked --offline -p mf-daemon --example record_replay --example side_replay
cargo build --release --locked --offline -p mf-reference --example ordered_fixture --example ordered_traces
cargo test --release --locked --offline --lib --no-run -p mf-air -p mf-platform
```

Supply the two paths printed by the last command, in AIR then platform order.

```sh
python3 -B tools/air-replay/run.py target/release/examples "$air_tests" "$platform_tests"
```

The independent bank runs in three fresh processes. The driver checks
48 ordered traces and 28 switch outcomes. Store writes occur only in
disposable test directories through the platform unit-test executable.

The byte checks and local checks have different scopes. A definition can be
refused on the wire before its later rule, rights or domain checks would run.
The isolated tests call the corresponding production functions directly.
They grant no registration. When two faults belong to separate functions
that the encoded input cannot reach together, the local calls establish
only the individual answers. A compact count checks its numeric bound
alone. A repeated list that exceeds the exchange budget uses only its count
prefix. No admitted program or complete ordering follows from those checks.

The driver first checks the vector manifest, including counts and digests.
Run the omission and stale-proof tests with
`python3 -B -m unittest discover -s tools/air-replay`.

### First refusals

For seven pairs, `orders.py` tests one exchange with both faults, each fault
alone and neither fault. It uses registered operations as controls. A changed
definition can fail in phase 4 before lookup. The lookup case deliberately
changes the meaning digest. With neither fault, `reduce_max` reaches the
phase 6 promise check. The other controls are accepted.

Two specific combinations remain local checks. No v1 operation has a fresh
source, so a definition cannot reach an invalid fresh range after source
validation (§5.5). The three tables with an `AxisMissing` need (`roll`,
`reduce_sum`, `reduce_max`) have no signature constraints to fail after
substitution (§13.1, row step 11).

### Ordered proof

With Lean 4.36.0 on PATH, run the following from the repository root.

```sh
PYTHONPATH=tools/air-se3-vectors python3 -B tools/air-replay/worked.py \
  "$platform_tests" target/release/examples/ordered_fixture --proof Worked.lean
```

This checks the two reloads and worker traces, then derives each row and
the selected arms from the reloaded records. The theorem binds the two root
and record IDs to the published graphs. It covers the confirmed write, the
empty-axis visit and the log and strict positions for each selector and
length. The command creates the source once. On later runs it compares the
entire file with a new projection, including the theorem. Lean receives
those exact bytes, and the command checks its fresh axiom report. The
ordinary replay runs the reload and trace checks without invoking Lean.
