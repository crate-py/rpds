"""
The type stub should describe what the extension module actually has.
"""

from pathlib import Path
import ast

import pytest

import rpds

STUB = Path(__file__).parent.parent / "rpds.pyi"
CLASSES = ["HashTrieMap", "HashTrieSet", "List", "Stack", "Queue"]

# The stub gets these from Mapping and frozenset.
INHERITED = {
    "HashTrieMap": {"get"},
    "HashTrieSet": {
        "difference",
        "intersection",
        "symmetric_difference",
        "union",
    },
}


def stub_members():
    members = {}
    for node in ast.parse(STUB.read_text()).body:
        if isinstance(node, ast.ClassDef):
            members[node.name] = {
                item.name: any(
                    isinstance(d, ast.Name) and d.id == "property"
                    for d in item.decorator_list
                )
                for item in node.body
                if isinstance(item, ast.FunctionDef)
            }
    return members


@pytest.mark.parametrize("name", CLASSES)
def test_stub_declares_the_class(name):
    assert name in stub_members()


@pytest.mark.parametrize("name", CLASSES)
def test_public_methods_and_properties_are_in_the_stub(name):
    runtime = vars(getattr(rpds, name))
    public = {attr for attr in runtime if not attr.startswith("_")}
    declared = stub_members()[name]
    missing = public - set(declared) - INHERITED.get(name, set())
    assert not missing, f"{name} has no stub for {sorted(missing)}"


@pytest.mark.parametrize("name", CLASSES)
def test_properties_in_the_stub_are_properties_at_runtime(name):
    cls = getattr(rpds, name)
    for attr, is_property in stub_members()[name].items():
        if attr.startswith("_") or not hasattr(cls, attr):
            continue
        runtime_is_property = not callable(getattr(cls, attr)) or isinstance(
            vars(cls).get(attr),
            property,
        )
        assert is_property == runtime_is_property, f"{name}.{attr}"
