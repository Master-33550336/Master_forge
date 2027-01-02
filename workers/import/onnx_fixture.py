"""Tiny external-data fixture. Its local function produces both F32 and Boolean."""
import struct

from importer import environment


def fixture():
    environment()
    from onnx import TensorProto, external_data_helper, helper

    ops = helper.make_opsetid("", 17)
    domain = "fixture"
    local = helper.make_function(
        domain, "OffsetAndCompare", ["x", "w", "zero"], ["s", "p"],
        [helper.make_node("Add", ["x", "w"], ["s"]),
         helper.make_node("Greater", ["s", "zero"], ["p"])],
        [ops],
    )
    raw = struct.pack("<2f", -3, 2)
    weight = helper.make_tensor("weight", TensorProto.FLOAT, [2], raw, raw=True)
    name = "model.onnx_data"
    external_data_helper.set_external_data(weight, name, offset=4, length=len(raw))
    weight.ClearField("raw_data")
    call = helper.make_node(local.name, ["input", "weight", "zero"],
                            ["sum", "positive"], domain=domain)
    port = helper.make_tensor_value_info
    graph = helper.make_graph(
        [call], "offset",
        [port("input", TensorProto.FLOAT, [2]), port("zero", TensorProto.FLOAT, [2])],
        [port("sum", TensorProto.FLOAT, [2]), port("positive", TensorProto.BOOL, [2])],
        initializer=[weight],
    )
    model = helper.make_model(graph, functions=[local],
                              opset_imports=[ops, helper.make_opsetid(domain, 1)])
    # A distinct prefix and suffix expose lookups that ignore the slice.
    return model, {name: struct.pack("<f", 9) + raw + struct.pack("<f", 5)}
