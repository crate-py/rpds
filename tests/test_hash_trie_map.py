"""
Modified from the pyrsistent test suite.

Pre-modification, these were MIT licensed, and are copyright:

    Copyright (c) 2022 Tobias Gustafsson

    Permission is hereby granted, free of charge, to any person
    obtaining a copy of this software and associated documentation
    files (the "Software"), to deal in the Software without
    restriction, including without limitation the rights to use,
    copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the
    Software is furnished to do so, subject to the following
    conditions:

    The above copyright notice and this permission notice shall be
    included in all copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
    EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
    OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
    NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
    HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
    WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
    FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
    OTHER DEALINGS IN THE SOFTWARE.
"""

from collections import abc
from fractions import Fraction
from operator import eq, ge, gt, le, lt, methodcaller, ne
import pickle
import sysconfig

import pytest

from rpds import HashTrieMap, HashTrieSet

# see https://github.com/python/cpython/issues/127065,
# remove this when the CPython bug is fixed in a released version
if bool(sysconfig.get_config_var("Py_GIL_DISABLED")):

    def methodcaller(name, /, *args, **kwargs):
        def caller(obj):
            return getattr(obj, name)(*args, **kwargs)

        return caller


def test_instance_of_hashable():
    assert isinstance(HashTrieMap(), abc.Hashable)


def test_instance_of_map():
    assert isinstance(HashTrieMap(), abc.Mapping)


def test_literalish_works():
    assert HashTrieMap() == HashTrieMap()
    assert HashTrieMap(a=1, b=2) == HashTrieMap({"a": 1, "b": 2})


def test_empty_initialization():
    a_map = HashTrieMap()
    assert len(a_map) == 0


def test_initialization_with_one_element():
    the_map = HashTrieMap({"a": 2})
    assert len(the_map) == 1
    assert the_map["a"] == 2
    assert "a" in the_map

    empty_map = the_map.remove("a")
    assert len(empty_map) == 0
    assert "a" not in empty_map


def test_index_non_existing_raises_key_error():
    m1 = HashTrieMap()
    with pytest.raises(KeyError) as error:
        m1["foo"]

    assert str(error.value) == "'foo'"


def test_remove_non_existing_element_raises_key_error():
    m1 = HashTrieMap(a=1)

    with pytest.raises(KeyError) as error:
        m1.remove("b")

    assert str(error.value) == "'b'"


def test_various_iterations():
    assert {"a", "b"} == set(HashTrieMap(a=1, b=2))
    assert ["a", "b"] == sorted(HashTrieMap(a=1, b=2).keys())
    assert [1, 2] == sorted(HashTrieMap(a=1, b=2).values())
    assert {("a", 1), ("b", 2)} == set(HashTrieMap(a=1, b=2).items())

    pm = HashTrieMap({k: k for k in range(100)})
    assert len(pm) == len(pm.keys())
    assert len(pm) == len(pm.values())
    assert len(pm) == len(pm.items())
    ks = pm.keys()
    assert all(k in pm for k in ks)
    assert all(k in ks for k in ks)
    us = pm.items()
    assert all(pm[k] == v for (k, v) in us)
    vs = pm.values()
    assert all(v in vs for v in vs)


def test_initialization_with_two_elements():
    map1 = HashTrieMap({"a": 2, "b": 3})
    assert len(map1) == 2
    assert map1["a"] == 2
    assert map1["b"] == 3

    map2 = map1.remove("a")
    assert "a" not in map2
    assert map2["b"] == 3


def test_initialization_with_many_elements():
    init_dict = {str(x): x for x in range(1700)}
    the_map = HashTrieMap(init_dict)

    assert len(the_map) == 1700
    assert the_map["16"] == 16
    assert the_map["1699"] == 1699
    assert the_map.insert("256", 256) == the_map

    new_map = the_map.remove("1600")
    assert len(new_map) == 1699
    assert "1600" not in new_map
    assert new_map["1601"] == 1601

    # Some NOP properties
    assert new_map.discard("18888") == new_map
    assert "19999" not in new_map
    assert new_map["1500"] == 1500
    assert new_map.insert("1500", new_map["1500"]) == new_map


def test_access_non_existing_element():
    map1 = HashTrieMap()
    assert len(map1) == 0

    map2 = map1.insert("1", 1)
    assert "1" not in map1
    assert map2["1"] == 1
    assert "2" not in map2


def test_overwrite_existing_element():
    map1 = HashTrieMap({"a": 2})
    map2 = map1.insert("a", 3)

    assert len(map2) == 1
    assert map2["a"] == 3


def test_hashing():
    o = object()

    assert hash(HashTrieMap([(o, o), (1, o)])) == hash(
        HashTrieMap([(o, o), (1, o)]),
    )
    assert hash(HashTrieMap([(o, o), (1, o)])) == hash(
        HashTrieMap([(1, o), (o, o)]),
    )
    assert hash(HashTrieMap([(o, "foo")])) == hash(HashTrieMap([(o, "foo")]))
    assert hash(HashTrieMap()) == hash(HashTrieMap([]))

    assert hash(HashTrieMap({1: 2})) != hash(HashTrieMap({1: 3}))
    assert hash(HashTrieMap({o: 1})) != hash(HashTrieMap({o: o}))
    assert hash(HashTrieMap([])) != hash(HashTrieMap([(o, 1)]))
    assert hash(HashTrieMap({1: 2, 3: 4})) != hash(HashTrieMap({1: 3, 2: 4}))


def test_same_hash_when_content_the_same_but_underlying_vector_size_differs():
    x = HashTrieMap({x: x for x in range(1000)})
    y = HashTrieMap({10: 10, 200: 200, 700: 700})

    for z in x:
        if z not in y:
            x = x.remove(z)

    assert x == y
    # assert hash(x) == hash(y)  # noqa: ERA001


class HashabilityControlled:
    hashable = True

    def __hash__(self):
        if self.hashable:
            return 4  # Proven random
        raise ValueError("I am not currently hashable.")


def test_map_does_not_hash_values_on_second_hash_invocation():
    hashable = HashabilityControlled()
    x = HashTrieMap(dict(el=hashable))
    hash(x)

    hashable.hashable = False
    with pytest.raises(
        TypeError,
        match=r"Unhashable type in HashTrieMap of key 'el'",
    ):
        hash(x)


@pytest.mark.parametrize("values", [{}, {"a": 1, "b": 2, "c": 3}])
def test_equal(values):
    x = HashTrieMap(values)
    y = HashTrieMap(values)

    assert x == y
    assert not (x != y)

    assert y == x
    assert not (y != x)


def test_equal_with_different_insertion_order():
    x = HashTrieMap([(i, i) for i in range(50)])
    y = HashTrieMap([(i, i) for i in range(49, -1, -1)])

    assert x == y
    assert not (x != y)

    assert y == x
    assert not (y != x)


def test_not_equal():
    x = HashTrieMap(a=1, b=2, c=3)
    y = HashTrieMap(a=1, b=2)

    assert x != y
    assert not (x == y)

    assert y != x
    assert not (y == x)


def test_not_equal_to_dict():
    x = HashTrieMap(a=1, b=2, c=3)
    y = dict(a=1, b=2, d=4)

    assert x != y
    assert not (x == y)

    assert y != x
    assert not (y == x)


def test_update_with_multiple_arguments():
    # If same value is present in multiple sources, the rightmost is used.
    x = HashTrieMap(a=1, b=2, c=3)
    y = x.update(HashTrieMap(b=4, c=5), {"c": 6})

    assert y == HashTrieMap(a=1, b=4, c=6)


def test_update_one_argument():
    x = HashTrieMap(a=1)

    assert x.update({"b": 2}) == HashTrieMap(a=1, b=2)


def test_update_no_arguments():
    x = HashTrieMap(a=1)

    assert x.update() == x


class HashDummy:
    def __hash__(self):
        return 6528039219058920  # Hash of '33'

    def __eq__(self, other):
        return self is other


def test_iteration_with_many_elements():
    values = list(range(2000))
    keys = [str(x) for x in values]
    init_dict = dict(zip(keys, values))

    hash_dummy1 = HashDummy()
    hash_dummy2 = HashDummy()

    # Throw in a couple of hash collision nodes to tests
    # those properly as well
    init_dict[hash_dummy1] = 12345
    init_dict[hash_dummy2] = 54321
    a_map = HashTrieMap(init_dict)

    actual_values = set()
    actual_keys = set()

    for k, v in a_map.items():
        actual_values.add(v)
        actual_keys.add(k)

    assert actual_keys == {*keys, hash_dummy1, hash_dummy2}
    assert actual_values == {*values, 12345, 54321}


def test_repr():
    rep = repr(HashTrieMap({"foo": "12", "": 37}))
    assert rep in {
        "HashTrieMap({'foo': '12', '': 37})",
        "HashTrieMap({'': 37, 'foo': '12'})",
    }


def test_str():
    s = str(HashTrieMap({1: 2, 3: 4}))
    assert s == "HashTrieMap({1: 2, 3: 4})" or s == "HashTrieMap({3: 4, 1: 2})"


def test_empty_truthiness():
    assert HashTrieMap(a=1)
    assert not HashTrieMap()


def test_iterable():
    m = HashTrieMap((i, i * 2) for i in range(3))
    assert m == HashTrieMap({0: 0, 1: 2, 2: 4})


def test_convert_hashtriemap():
    m = HashTrieMap({i: i * 2 for i in range(3)})
    assert HashTrieMap.convert({i: i * 2 for i in range(3)}) == m


def test_fast_convert_hashtriemap():
    m = HashTrieMap({i: i * 2 for i in range(3)})
    assert HashTrieMap.convert(m) is m


# Non-pyrsistent-test-suite tests


def test_more_eq():
    o = object()

    assert HashTrieMap([(o, o), (1, o)]) == HashTrieMap([(o, o), (1, o)])
    assert HashTrieMap([(o, "foo")]) == HashTrieMap([(o, "foo")])
    assert HashTrieMap() == HashTrieMap([])

    assert HashTrieMap({1: 2}) != HashTrieMap({1: 3})
    assert HashTrieMap({o: 1}) != HashTrieMap({o: o})
    assert HashTrieMap([]) != HashTrieMap([(o, 1)])


def test_pickle():
    assert pickle.loads(
        pickle.dumps(HashTrieMap([(1, 2), (3, 4)])),
    ) == HashTrieMap([(1, 2), (3, 4)])


def test_get():
    m1 = HashTrieMap({"foo": "bar"})
    assert m1.get("foo") == "bar"
    assert m1.get("baz") is None
    assert m1.get("spam", "eggs") == "eggs"


@pytest.mark.parametrize(
    "view",
    [pytest.param(methodcaller(p), id=p) for p in ["keys", "values", "items"]],
)
@pytest.mark.parametrize(
    "cls",
    [
        abc.Set,
        abc.MappingView,
        abc.KeysView,
        abc.ValuesView,
        abc.ItemsView,
    ],
)
def test_views_abc(view, cls):
    m, d = HashTrieMap(), {}
    assert isinstance(view(m), cls) == isinstance(view(d), cls)


def test_keys():
    d = HashTrieMap({1: 2, 3: 4})
    k = d.keys()

    assert 1 in k
    assert 2 not in k
    assert object() not in k

    assert len(k) == 2

    assert k == d.keys()
    assert k == HashTrieMap({1: 2, 3: 4}).keys()
    assert k == {1, 3}

    assert k != iter({1, 3})
    assert k != {1, 2, 3}
    assert k != {1, 4}
    assert not k == {1, 4}

    assert k != object()


def test_keys_setlike():
    assert {1: 2, 3: 4}.keys() & HashTrieMap({1: 2}).keys() == {1}
    assert {1: 2, 3: 4}.keys() & HashTrieMap({1: 2}).keys() != {1, 2}
    assert HashTrieMap({1: 2}).keys() & {1: 2, 3: 4}.keys() == {1}
    assert HashTrieMap({1: 2}).keys() & {1: 2, 3: 4}.keys() != {2}
    assert not HashTrieMap({1: 2}).keys() & {}.keys()
    assert HashTrieMap({1: 2}).keys() & {1} == {1}
    assert HashTrieMap({1: 2}).keys() & [1] == {1}

    assert HashTrieMap({1: 2}).keys() | {3} == {1, 3}
    assert HashTrieMap({1: 2}).keys() | [3] == {1, 3}

    # these don't really exist on the KeysView protocol but it's nice to have
    s = (1, "foo")
    assert HashTrieMap({1: 2, "foo": 7}).keys().intersection(s) == set(s)
    assert not HashTrieMap({1: 2}).keys().intersection({})
    assert HashTrieMap({1: 2}).keys().union({3}) == {1, 3}

    assert HashTrieMap({1: 2, 3: 4}).keys() < {1, 2, 3}
    assert HashTrieMap({1: 2, 3: 4}).keys() <= {1, 2, 3}
    assert not HashTrieMap({1: 2}).keys() < {1}
    assert HashTrieMap({1: 2}).keys() > set()
    assert HashTrieMap({1: 2}).keys() >= set()


@pytest.mark.parametrize(
    "other",
    [{1, 5}, [1, 1, 5], {1: 0, 5: 0}.keys(), HashTrieSet({1, 5})],
)
def test_keys_difference_and_disjointness(other):
    k = HashTrieMap({1: 2, 3: 4}).keys()

    assert k - other == {3}
    assert k.difference(other) == {3}
    assert k ^ other == {3, 5}
    assert k.symmetric_difference(other) == {3, 5}

    assert not k.isdisjoint(other)
    assert k.isdisjoint({5})
    assert k.isdisjoint([])

    assert not k - k
    assert not k ^ k
    assert k - [] == k


@pytest.mark.parametrize("cls", [set, frozenset, HashTrieSet])
def test_keys_reflected_operators(cls):
    k = HashTrieMap({1: 2, 3: 4}).keys()
    other = cls({1, 5})

    assert other & k == {1}
    assert other | k == {1, 3, 5}
    assert other - k == {5}
    assert other ^ k == {3, 5}


def test_keys_repr():
    m = HashTrieMap({"foo": 3, 37: "bar"})
    assert repr(m.keys()) in {
        "keys_view({'foo', 37})",
        "keys_view({37, 'foo'})",
    }


def test_values():
    d = HashTrieMap({1: 2, 3: 4})
    v = d.values()

    assert 2 in v
    assert 3 not in v
    assert object() not in v

    assert len(v) == 2

    assert v == v
    # https://bugs.python.org/issue12445 which was WONTFIXed
    assert v != HashTrieMap({1: 2, 3: 4}).values()
    assert v != [2, 4]

    assert set(v) == {2, 4}


def test_values_repr():
    m = HashTrieMap({"foo": 3, 37: "bar", "baz": 3})
    assert repr(m.values()) in {
        "values_view(['bar', 3, 3])",
        "values_view([3, 'bar', 3])",
        "values_view([3, 3, 'bar'])",
    }


def test_items():
    d = HashTrieMap({1: 2, 3: 4})
    i = d.items()

    assert (1, 2) in i
    assert (1, 4) not in i

    assert len(i) == 2

    assert i == d.items()
    assert i == HashTrieMap({1: 2, 3: 4}).items()
    assert i == {(1, 2), (3, 4)}

    assert i != iter({(1, 2), (3, 4)})
    assert i != {(1, 2, 3), (3, 4, 5)}
    assert i == {1: 2, 3: 4}.items()
    assert i != {(1, 2), (3, 4), (5, 6)}
    assert i != {(1, 2)}
    assert not i == {1, 4}

    assert i != object()


def test_items_setlike():
    assert {1: 2, 3: 4}.items() & HashTrieMap({1: 2}).items() == {(1, 2)}
    assert {1: 2, 3: 4}.items() & HashTrieMap({1: 2}).items() != {(1, 2), 3}

    assert HashTrieMap({1: 2}).items() & {1: 2, 3: 4}.items() == {(1, 2)}
    assert HashTrieMap({1: 2}).items() & {1: 2, 3: 4}.items() != {(3, 4)}
    assert not HashTrieMap({1: 2}).items() & {}.items()

    assert HashTrieMap({1: 2}).items() & [(1, 2)] == {(1, 2)}
    assert HashTrieMap({1: 2}).items() & [[1, 2]] == set()

    assert HashTrieMap({1: 2}).items() | {(3, 4)} == {(1, 2), (3, 4)}
    assert HashTrieMap({1: 2}).items() | [7] == {(1, 2), 7}

    s = ((1, 2), ("foo", 37))
    assert HashTrieMap({1: 2, "foo": 7}).items().intersection(s) == {(1, 2)}
    assert not HashTrieMap({1: 2}).items().intersection({})

    assert HashTrieMap({1: 2}).items().union({3}) == {(1, 2), 3}

    assert HashTrieMap({1: 2, 3: 4}).items() < {(1, 2), (3, 4), ("foo", "bar")}
    assert HashTrieMap({1: 2, 3: 4}).items() <= {(1, 2), (3, 4)}
    assert not HashTrieMap({1: 2}).keys() < {1}
    assert HashTrieMap({1: 2}).items() > set()
    assert HashTrieMap({1: 2}).items() >= set()


def test_items_difference_and_disjointness():
    i = HashTrieMap({1: 2, 3: 4}).items()
    other = {(1, 2), (3, 5)}

    assert i - other == {(3, 4)}
    assert i.difference(other) == {(3, 4)}
    assert i ^ other == {(3, 4), (3, 5)}
    assert i.symmetric_difference(other) == {(3, 4), (3, 5)}

    assert other & i == {(1, 2)}
    assert other | i == {(1, 2), (3, 4), (3, 5)}
    assert other - i == {(3, 5)}
    assert other ^ i == {(3, 4), (3, 5)}

    assert not i.isdisjoint(other)
    assert i.isdisjoint([(1, 3), 1])


@pytest.mark.parametrize("view", ["keys", "items"])
def test_view_operators_with_invalid_operands(view):
    v = getattr(HashTrieMap({1: 2}), view)()
    for other in (5, [[]]):
        with pytest.raises(TypeError):
            v - other
        with pytest.raises(TypeError):
            v ^ other
    with pytest.raises(TypeError):
        v.isdisjoint(5)


def test_items_repr():
    m = HashTrieMap({"foo": 3, 37: "bar", "baz": 3})
    assert repr(m.items()) in {
        "items_view([('foo', 3), (37, 'bar'), ('baz', 3)])",
        "items_view([('foo', 3), ('baz', 3), (37, 'bar')])",
        "items_view([(37, 'bar'), ('foo', 3), ('baz', 3)])",
        "items_view([(37, 'bar'), ('baz', 3), ('foo', 3)])",
        "items_view([('baz', 3), (37, 'bar'), ('foo', 3)])",
        "items_view([('baz', 3), ('foo', 3), (37, 'bar')])",
    }


def test_fromkeys():
    keys = list(range(10))
    got = HashTrieMap.fromkeys(keys)
    expected = HashTrieMap((i, None) for i in keys)
    assert got == HashTrieMap(dict.fromkeys(keys)) == expected


def test_fromkeys_explicit_value():
    keys = list(range(10))
    expected = HashTrieMap((i, "foo") for i in keys)
    got = HashTrieMap.fromkeys(keys, "foo")
    expected = HashTrieMap((i, "foo") for i in keys)
    assert got == HashTrieMap(dict.fromkeys(keys, "foo")) == expected


def test_fromkeys_explicit_value_not_copied():
    keys = list(range(5))

    got = HashTrieMap.fromkeys(keys, [])
    got[3].append(1)

    assert got == HashTrieMap((i, [1]) for i in keys)


def test_update_with_iterable_of_kvs():
    assert HashTrieMap({1: 2}).update(iter([(3, 4), ("5", 6)])) == HashTrieMap(
        {
            1: 2,
            3: 4,
            "5": 6,
        },
    )


@pytest.mark.parametrize(
    ("left", "right"),
    [
        ({"a": None}, {"b": None}),
        ({"a": 1, "b": None}, {"a": 1, "c": None}),
        ({"a": 1, "b": 2}, {"a": 1, "b": 3}),
    ],
)
def test_unequal_maps_with_equal_lengths(left, right):
    x, y = HashTrieMap(left), HashTrieMap(right)

    assert not (x == y)
    assert x != y
    assert not (y == x)
    assert y != x


@pytest.mark.parametrize("compare", [eq, ne])
def test_value_comparison_errors_propagate(compare):
    class BadEquality:
        __hash__ = None

        def __eq__(self, other):
            raise ValueError("value comparison failed")

    left, right = {"a": BadEquality()}, {"a": object()}
    for factory in [dict, HashTrieMap]:
        with pytest.raises(ValueError, match="value comparison failed"):
            compare(factory(left), factory(right))


def test_inequality_uses_value_equality():
    class AlwaysBoth:
        __hash__ = None

        def __eq__(self, other):
            return True

        def __ne__(self, other):
            return True

    class NeverEither:
        __hash__ = None

        def __eq__(self, other):
            return False

        def __ne__(self, other):
            return False

    for factory in [dict, HashTrieMap]:
        x, y = factory(a=AlwaysBoth()), factory(a=AlwaysBoth())
        assert x == y
        assert not (x != y)

        x, y = factory(a=NeverEither()), factory(a=NeverEither())
        assert not (x == y)
        assert x != y


@pytest.mark.parametrize("compare", [lt, le, gt, ge])
def test_ordering_comparisons_are_not_supported(compare):
    with pytest.raises(TypeError):
        compare(HashTrieMap(a=1), HashTrieMap(a=2))


def test_comparison_reflects_for_other_types():
    class AlwaysEqual:
        __hash__ = None

        def __eq__(self, other):
            return True

        def __ne__(self, other):
            return False

    m = HashTrieMap(a=1)
    other = AlwaysEqual()
    assert m == other
    assert not (m != other)


def test_comparison_short_circuits_identical_values():
    class BadEquality:
        __hash__ = None

        def __eq__(self, other):
            raise ValueError("identical values must not be compared")

    for value in [BadEquality(), float("nan")]:
        for factory in [dict, HashTrieMap]:
            x, y = factory(a=value), factory(a=value)
            assert x == y
            assert not (x != y)


def test_comparison_compares_distinct_nan_values():
    # Opposite signs keep these NaNs distinct on PyPy as well as CPython.
    left, right = float("nan"), -float("nan")
    assert left is not right
    for factory in [dict, HashTrieMap]:
        x, y = factory(a=left), factory(a=right)
        assert not (x == y)
        assert x != y


def test_comparison_short_circuits_shared_root():
    class BadKey:
        def __hash__(self):
            return 1

        def __eq__(self, other):
            raise ValueError("shared-root keys must not be compared")

    class BadValue:
        __hash__ = None

        def __eq__(self, other):
            raise ValueError("shared-root values must not be compared")

    for key in [BadKey(), float("nan")]:
        absent = 0 if hash(key) != 0 else 1
        m = HashTrieMap({key: BadValue()})
        discarded = m.discard(absent)
        updated = m.update()
        assert discarded is not m
        assert updated is not m
        for other in [m, discarded, updated]:
            assert m == other
            assert not (m != other)
            assert other == m
            assert not (other != m)


def test_items_contains_short_circuits_identical_values():
    class BadEquality:
        __hash__ = None

        def __eq__(self, other):
            raise ValueError("identical values must not be compared")

    for value in [BadEquality(), float("nan")]:
        for factory in [dict, HashTrieMap]:
            items = factory(a=value).items()
            assert ("a", value) in items

    left, right = float("nan"), -float("nan")
    assert left is not right
    for factory in [dict, HashTrieMap]:
        assert ("a", right) not in factory(a=left).items()


def test_key_identity_short_circuits_comparison():
    class BadKey:
        def __hash__(self):
            return 1

        def __eq__(self, other):
            raise ValueError("identical keys must not be compared")

    for key in [BadKey(), float("nan")]:
        m1 = HashTrieMap({key: 1})
        m2 = HashTrieMap.fromkeys([key], 1)
        assert key in m1
        assert key in m2
        assert m1[key] == 1
        assert m2[key] == 1
        assert m1.get(key) == 1
        assert m1 == m2
        assert not (m1 != m2)
        assert m1.insert(key, 2) == HashTrieMap({key: 2})
        assert m1.remove(key) == HashTrieMap()


def test_distinct_nan_keys_are_not_equal():
    left, right = float("nan"), -float("nan")
    assert left is not right
    m1 = HashTrieMap({left: 1})
    m2 = HashTrieMap({right: 1})
    assert right not in m1
    assert m1 != m2
    assert not (m1 == m2)


def test_key_equality_uses_rich_comparison():
    class TruthyEqKey:
        def __hash__(self):
            return 42

        def __eq__(self, other):
            return 1 if isinstance(other, TruthyEqKey) else 0

    m = HashTrieMap({1: "one"})
    assert Fraction(1, 1) in m
    assert m[Fraction(1, 1)] == "one"
    assert m == HashTrieMap({Fraction(1, 1): "one"})
    assert HashTrieMap({Fraction(1, 1): "one"}) == m

    k1, k2 = TruthyEqKey(), TruthyEqKey()
    assert HashTrieMap({k1: "a"})[k2] == "a"
    assert HashTrieMap({k1: "a"}) == HashTrieMap({k2: "a"})


def test_key_comparison_errors_propagate():
    class BadKey:
        def __hash__(self):
            return 1

        def __eq__(self, other):
            raise ValueError("key comparison failed")

    k1, k2 = BadKey(), BadKey()
    m1 = HashTrieMap({k1: 1})
    m2 = HashTrieMap({k2: 1})

    operations = [
        lambda: k2 in m1,
        lambda: m1[k2],
        lambda: m1.get(k2),
        lambda: m1.insert(k2, 2),
        lambda: m1.remove(k2),
        lambda: m1.discard(k2),
        lambda: m1 == m2,
        lambda: m1 != m2,
        lambda: HashTrieMap([(k1, 1), (k2, 2)]),
        lambda: HashTrieMap.fromkeys([k1, k2]),
        lambda: m1.update({k2: 2}),
        lambda: m1.update(m2),
        lambda: k2 in m1.keys(),
        lambda: (k2, 1) in m1.items(),
        lambda: m1.keys() == {k2},
    ]
    for op in operations:
        with pytest.raises(ValueError, match="key comparison failed"):
            op()

    assert m1[k1] == 1


@pytest.mark.parametrize("compare", [lt, le, gt, ge])
@pytest.mark.parametrize("other", [[1], (1,), {1: 2}, 1])
def test_keys_ordering_against_non_set_raises_type_error(compare, other):
    with pytest.raises(TypeError):
        compare(HashTrieMap({1: 2}).keys(), other)


def test_keys_comparison_reflects_and_fast_paths():
    class AlwaysEqual:
        __hash__ = None

        def __eq__(self, other):
            return True

        def __ne__(self, other):
            return False

    class BadKey:
        def __hash__(self):
            return 1

        def __eq__(self, other):
            raise ValueError("shared-root keys must not be compared")

    m = HashTrieMap({1: "a", 2: "b"})
    keys = m.keys()
    assert keys == HashTrieSet([1, 2])
    assert keys < HashTrieSet([1, 2, 3])
    assert keys <= HashTrieSet([1, 2])
    assert keys > HashTrieSet([1])
    assert keys >= HashTrieSet([1, 2])
    assert keys == AlwaysEqual()
    assert not (keys != AlwaysEqual())

    bm = HashTrieMap({BadKey(): 1})
    bkeys = bm.keys()
    other_bkeys = bm.discard(0).keys()
    assert bkeys == other_bkeys
    assert not (bkeys != other_bkeys)
    assert bkeys <= other_bkeys
    assert bkeys >= other_bkeys
    assert not (bkeys < other_bkeys)
    assert not (bkeys > other_bkeys)


@pytest.mark.parametrize("compare", [lt, le, gt, ge])
@pytest.mark.parametrize("other", [[(1, 2)], ((1, 2),), {1: 2}, 1])
def test_items_ordering_against_non_set_raises_type_error(compare, other):
    with pytest.raises(TypeError):
        compare(HashTrieMap({1: 2}).items(), other)


def test_items_membership_and_setlike_with_non_pair_elements():
    m = HashTrieMap({"a": 1, "b": 2})
    items = m.items()

    for missing in [1, (), ("a",), ("a", 1, 2), ["a", 1]]:
        assert missing not in items

    with pytest.raises(TypeError):
        assert ([], 1) in items

    assert not (items > {1})
    assert not (items >= {1})
    assert not (items > {()})
    assert not (items >= {()})
    assert not (items > {("a", 1, 2)})
    assert not (items & {1})
    assert not (items & {()})
    assert not (items & {("a", 1, 2)})


def test_items_comparison_reflects_and_fast_paths():
    class AlwaysEqual:
        __hash__ = None

        def __eq__(self, other):
            return True

        def __ne__(self, other):
            return False

    class BadKey:
        def __hash__(self):
            return 1

        def __eq__(self, other):
            raise ValueError("shared-root keys must not be compared")

    class BadValue:
        __hash__ = None

        def __eq__(self, other):
            raise ValueError("shared-root values must not be compared")

    m1 = HashTrieMap({"a": 1})
    m2 = HashTrieMap({"a": 1, "b": 2})
    assert m1.items() < m2.items()
    assert m1.items() <= m2.items()
    assert m2.items() > m1.items()
    assert m2.items() >= m1.items()
    assert not (m1.items() > m2.items())
    assert not (m2.items() < m1.items())
    assert m1.items() == AlwaysEqual()
    assert not (m1.items() != AlwaysEqual())

    bm = HashTrieMap({BadKey(): BadValue()})
    bitems = bm.items()
    other_bitems = bm.discard(0).items()
    assert bitems == other_bitems
    assert not (bitems != other_bitems)
    assert bitems <= other_bitems
    assert bitems >= other_bitems
    assert not (bitems < other_bitems)
    assert not (bitems > other_bitems)


def test_remove_and_discard_compare_key_once():
    calls = 0

    class CountingKey:
        def __hash__(self):
            return 7

        def __eq__(self, other):
            nonlocal calls
            calls += 1
            return isinstance(other, CountingKey)

    m = HashTrieMap({CountingKey(): 1})

    calls = 0
    assert m.remove(CountingKey()) == HashTrieMap()
    assert calls == 1

    calls = 0
    assert m.discard(CountingKey()) == HashTrieMap()
    assert calls == 1


def test_copy_and_update_fast_paths():
    hash_calls = 0
    eq_calls = 0

    class CountingKey:
        def __hash__(self):
            nonlocal hash_calls
            hash_calls += 1
            return 1

        def __eq__(self, other):
            nonlocal eq_calls
            eq_calls += 1
            return self is other

    class BadValue:
        __hash__ = None

        def __eq__(self, other):
            raise ValueError("shared-root values must not be compared")

    k1, k2 = CountingKey(), CountingKey()
    value = BadValue()
    m = HashTrieMap({k1: value})

    hash_calls = 0
    eq_calls = 0

    copied = HashTrieMap(m)
    assert copied is not m
    assert copied == m
    assert hash_calls == 0
    assert eq_calls == 0

    with_kwds = HashTrieMap(m, extra=2)
    assert with_kwds["extra"] == 2
    assert with_kwds[k1] is value
    assert "extra" not in m

    hash_calls = 0
    eq_calls = 0

    from_empty = HashTrieMap().update(m)
    assert from_empty == m
    assert hash_calls == 0
    assert eq_calls == 0

    self_updated = m.update(m)
    assert self_updated == m
    assert hash_calls == 0
    assert eq_calls == 0

    empty_updated = m.update(HashTrieMap())
    assert empty_updated == m
    assert hash_calls == 0
    assert eq_calls == 0

    merged = HashTrieMap({0: "zero"}).update(m)
    assert hash_calls == 0
    assert eq_calls == 0
    assert merged[0] == "zero"
    assert merged[k1] is value

    m2 = HashTrieMap({k2: "two"})
    hash_calls = 0
    both = m.update(m2)
    assert hash_calls == 0
    assert both[k1] is value
    assert both[k2] == "two"

    assert HashTrieMap({1: "a", 2: "b"}).update(
        HashTrieMap({2: "c", 3: "d"}),
    ) == HashTrieMap({1: "a", 2: "c", 3: "d"})
