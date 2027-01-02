# Python worker tests

In `test*.py` or `*_test.py`, define each `test_*` once, directly on a top-level
`unittest.TestCase` subclass (sync or async, only `self`) or as a synchronous
module function with no arguments. The latter runs through
`unittest.FunctionTestCase`. Pytest imports, fixtures, markers, nested cases,
conditional definitions, generated tests, replacement decorators, namespace
writes and `load_tests` are unsupported. Put platform checks inside one test.
A skip reports `not checked` and fails the check.

Use `@needs_worker_venv` directly on each test that requires an installed worker
package. The decorator returns the original function. Keep package imports
inside the test or the functions it calls so discovery works without them.
`cargo xtask workers` and `cargo xtask ci` run all tests in the pinned environment
and reject skips. `cargo xtask workers --unmarked-only` runs the other tests and
lists every test reserved for the local gate with a count per worker.
