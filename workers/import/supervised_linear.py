"""Run only as a trusted fixture under the job supervisor."""
from importer import Linear, import_torch
from test_import import linear_weights


def check():
    raw = linear_weights()
    example = [[2, -3]]
    result = import_torch(Linear(raw, len(raw)), example, None)
    assert result.kind == "Captured", result
    record = result.record
    assert record["depth_achieved"] == 2
    assert record["capabilities"]["verified"] is False
    assert "Denied" in record["capabilities"]["differentiable"]
    check = record["comparison"]
    assert check["example"] == example
    assert check["original"] == check["exported"] == [[8, -9]]
    assert check["equal"]
    return record
