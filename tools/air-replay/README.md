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
