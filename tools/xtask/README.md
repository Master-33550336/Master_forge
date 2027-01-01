# Python worker tests

In `test*.py` or `*_test.py`, define each `test_*` once, directly on a top-level
`unittest.TestCase` subclass (sync or async, only `self`) or as a synchronous
module function with no arguments. The latter runs through
`unittest.FunctionTestCase`. Pytest imports, fixtures, markers, nested cases,
conditional definitions, generated tests, replacement decorators, namespace
writes and `load_tests` are unsupported. Put platform checks inside one test.
A skip reports `not checked` and fails the check.
