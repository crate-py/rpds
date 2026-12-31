from collections.abc import Sequence
from operator import eq, ge, gt, le, lt, ne
import pickle
import sys

from hypothesis import given, settings, strategies as st
import pytest

from rpds import Vector

HUGE = sys.maxsize + 1

#: Lengths around which the underlying tree changes shape.
BOUNDARY_LENGTHS = [
    *[0, 1, 31, 32, 33],
    *[1023, 1024, 1025, 1056, 1057],
    *[32768, 32769],
]


class BadEquality:
    __hash__ = None

    def __eq__(self, other):
        raise ValueError("element comparison failed")


def test_literalish_works():
    assert Vector(1, 2, 3) == Vector([1, 2, 3])
    assert list(Vector(1, 2, 3)) == [1, 2, 3]


def test_from_iterable():
    assert Vector("asdf") == Vector(["a", "s", "d", "f"])
    assert Vector(each for each in [1, 2]) == Vector([1, 2])
    with pytest.raises(TypeError):
        Vector(1)


def test_from_iterable_propagates_errors():
    def broken():
        yield 1
        raise ValueError("iteration failed")

    with pytest.raises(ValueError, match="iteration failed"):
        Vector(broken())


def test_copy_from_existing_vector():
    v = Vector([1, 2, 3])
    copied = Vector(v)
    assert copied is not v
    assert copied == v
    assert copied.push_back(4) == Vector([1, 2, 3, 4])
    assert v == Vector([1, 2, 3])
    assert Vector(v, v) == Vector([v, v])


def test_is_a_sequence():
    assert isinstance(Vector(), Sequence)
    match Vector([1, 2, 3]):
        case [first, *rest]:
            assert (first, rest) == (1, [2, 3])
        case _:
            pytest.fail("Vector did not match a sequence pattern")


def test_len():
    assert len(Vector([1, 2, 3])) == 3
    assert len(Vector()) == 0


def test_truthiness():
    assert Vector([1])
    assert not Vector()


def test_iteration():
    assert list(Vector()) == []
    assert list(Vector([1, 2, 3])) == [1, 2, 3]


def test_iterator_is_independent():
    v = Vector([1, 2, 3])
    first, second = iter(v), iter(v)
    assert iter(first) is first
    assert next(first) == 1
    v = v.set(1, "changed").drop_last()
    assert list(first) == [2, 3]
    assert next(first, None) is None
    assert list(second) == [1, 2, 3]


def test_reversed():
    assert list(reversed(Vector([1, 2, 3]))) == [3, 2, 1]
    assert list(reversed(Vector())) == []


def test_getitem():
    v = Vector("abc")
    assert [v[i] for i in range(-3, 3)] == ["a", "b", "c", "a", "b", "c"]


def test_getitem_uses_dunder_index():
    class One:
        def __index__(self):
            return 1

    assert Vector("abc")[One()] == "b"
    assert Vector("abc").set(One(), "x") == Vector("axc")


@pytest.mark.parametrize(
    "index",
    [3, -4, sys.maxsize, -sys.maxsize - 1, HUGE, -HUGE - 1, 10**100],
)
def test_index_out_of_range(index):
    v = Vector("abc")
    with pytest.raises(IndexError):
        v[index]
    with pytest.raises(IndexError):
        v.set(index, "x")


def test_index_out_of_range_on_empty_vector():
    for index in 0, -1:
        with pytest.raises(IndexError):
            Vector()[index]
        with pytest.raises(IndexError):
            Vector().set(index, "x")


@pytest.mark.parametrize("index", ["1", 1.0, None])
def test_invalid_index_types(index):
    with pytest.raises(TypeError):
        Vector("abc")[index]
    with pytest.raises(TypeError):
        Vector("abc").set(index, "x")


def test_index_errors_propagate():
    class BadIndex:
        def __index__(self):
            raise ValueError("index failed")

    with pytest.raises(ValueError, match="index failed"):
        Vector("abc")[BadIndex()]
    with pytest.raises(ValueError, match="index failed"):
        Vector("abc").set(BadIndex(), "x")


@pytest.mark.parametrize(
    "index",
    [
        slice(None),
        slice(1, 3),
        slice(-2, None),
        slice(None, -2),
        slice(3, 1),
        slice(None, None, 2),
        slice(None, None, -1),
        slice(3, None, -2),
        slice(-100, 100),
        slice(-HUGE, HUGE),
        slice(1, None, sys.maxsize),
        slice(None, None, -HUGE),
    ],
)
def test_slice(index):
    v = Vector("abcde")
    assert isinstance(v[index], Vector)
    assert list(v[index]) == list("abcde")[index]
    assert v == Vector("abcde")


def test_slice_step_zero():
    with pytest.raises(ValueError, match="step cannot be zero"):
        Vector("abc")[::0]


def test_set():
    v = Vector("abc")
    assert v.set(0, "x") == Vector("xbc")
    assert v.set(-1, "x") == Vector("abx")
    assert v.set(-3, "x") == Vector("xbc")
    assert v == Vector("abc")


def test_push_back():
    v = Vector([1, 2])
    assert v.push_back(3) == Vector([1, 2, 3])
    assert v == Vector([1, 2])
    assert Vector().push_back(0) == Vector([0])


def test_drop_last():
    v = Vector([1, 2, 3])
    assert v.drop_last() == Vector([1, 2])
    assert v == Vector([1, 2, 3])
    assert Vector([1]).drop_last() == Vector()


def test_drop_last_empty():
    """
    rpds itself returns an Option<Vector> here but we try IndexError instead.
    """
    with pytest.raises(IndexError):
        Vector().drop_last()


@pytest.mark.parametrize("size", [32, 1024, 32768])
def test_drop_last_and_push_back_across_a_node_boundary(size):
    """
    The tree gains or loses a node (and here, a level) at each of these sizes.
    """
    elements = list(range(size + 1))
    v = Vector(elements)
    shrunk = v.drop_last().drop_last()
    regrown = shrunk.push_back("x").push_back("y").push_back("z")

    assert list(shrunk) == elements[:-2]
    assert list(regrown) == [*elements[:-2], "x", "y", "z"]
    assert list(v) == elements


def test_grow_and_shrink_one_at_a_time():
    v, versions = Vector(), []
    for n in range(1100):
        versions.append(v)
        v = v.push_back(n)
        assert (len(v), v.first, v.last, v[n // 2]) == (n + 1, 0, n, n // 2)
    for expected in reversed(versions):
        v = v.drop_last()
        assert v == expected
    assert v == Vector()


@pytest.mark.parametrize("size", [0, 1, 31, 32, 33, 1023, 1024, 1025])
def test_versions_from_the_same_vector_are_independent(size):
    elements = list(range(size))
    v = Vector(elements)
    left, right = v.push_back("left"), v.push_back("right")
    changed = left.set(0, "changed")

    assert list(left) == [*elements, "left"]
    assert list(right) == [*elements, "right"]
    assert list(changed) == ["changed", *[*elements, "left"][1:]]
    assert list(v) == elements


@pytest.mark.parametrize("size", [0, 1, 32, 33, 1024, 1025])
def test_equality_and_hash_ignore_how_a_vector_was_built(size):
    elements = list(range(size))
    v = Vector(elements)

    pushed = Vector()
    for each in elements:
        pushed = pushed.push_back(each)
    overwritten = Vector([None] * size)
    for i, each in enumerate(elements):
        overwritten = overwritten.set(i, each)
    dropped = Vector([*elements, "extra"]).drop_last()
    sliced = Vector(["extra", *elements, "extra"])[1:-1]

    for other in pushed, overwritten, dropped, sliced:
        assert other == v
        assert hash(other) == hash(v)


def test_slice_is_a_vector_of_its_own():
    v = Vector(range(100))
    part = v[50:57]
    assert (len(part), part[0], part[6], part[-7]) == (7, 50, 56, 50)
    for index in 7, -8:
        with pytest.raises(IndexError):
            part[index]
    assert part.set(0, "x").push_back("y") == Vector(
        ["x", 51, 52, 53, 54, 55, 56, "y"],
    )
    assert part == Vector(range(50, 57))
    assert v == Vector(range(100))


def test_none_and_nested_vectors_are_ordinary_elements():
    v = Vector([None, Vector([None])])
    assert v[0] is v.first is None
    assert v.push_back(None).last is None
    assert v.index(None) == 0
    assert v.count(None) == 1
    assert Vector([None]) in v
    assert v == Vector([None, Vector([None])])
    assert hash(v) == hash(Vector([None, Vector([None])]))
    assert v != Vector([None, Vector()])


def test_first_and_last():
    v = Vector([1, 2, 3])
    assert v.first == 1
    assert v.last == 3


def test_first_and_last_empty():
    with pytest.raises(IndexError):
        Vector().first
    with pytest.raises(IndexError):
        Vector().last


@pytest.mark.parametrize(
    "bounds",
    [
        (),
        (1,),
        (2,),
        (3,),
        (-1,),
        (-2,),
        (-100,),
        (100,),
        (0, 1),
        (0, 2),
        (0, -1),
        (1, -1),
        (0, 100),
        (0, -100),
        (3, 1),
        (0, None),
        (-HUGE, HUGE),
        (HUGE,),
        (0, -HUGE),
    ],
)
def test_index(bounds):
    """
    Bounds behave as they do for any other Sequence.
    """
    elements = ["a", "b", "c", "b"]
    v = Vector(elements)
    for value in "a", "b", "c", "missing":
        try:
            expected = Sequence.index(elements, value, *bounds)
        except ValueError:
            with pytest.raises(ValueError, match="not in vector"):
                v.index(value, *bounds)
        else:
            assert v.index(value, *bounds) == expected


def test_index_keyword_bounds():
    assert Vector("abab").index("b", start=2, stop=4) == 3


def test_index_invalid_bounds():
    with pytest.raises(TypeError):
        Vector("abc").index("a", "0")


def test_count():
    assert Vector("abab").count("b") == 2
    assert Vector("abab").count("c") == 0
    assert Vector().count("a") == 0


def test_contains():
    assert "b" in Vector("abc")
    assert "d" not in Vector("abc")
    assert "a" not in Vector()


def test_searches_find_identical_elements_first():
    nan, bad = float("nan"), BadEquality()
    for value in nan, bad:
        v = Vector([value])
        assert value in v
        assert v.index(value) == 0
        assert v.count(value) == 1


def test_search_errors_propagate():
    v = Vector([BadEquality()])
    with pytest.raises(ValueError, match="element comparison failed"):
        assert 1 in v
    with pytest.raises(ValueError, match="element comparison failed"):
        v.index(1)
    with pytest.raises(ValueError, match="element comparison failed"):
        v.count(1)


def test_equality():
    o = object()
    assert Vector([o, o]) == Vector([o, o])
    assert Vector() == Vector([])
    assert not (Vector([1, 2]) == Vector([1, 3]))
    assert not (Vector([o]) == Vector([o, o]))

    assert Vector([1, 2]) != Vector([1, 3])
    assert Vector([1, 2]) != Vector([1, 2, 3])
    assert not (Vector([o, o]) != Vector([o, o]))
    assert not (Vector() != Vector([]))


def test_not_equal_to_other_types():
    assert Vector([1]) != [1]
    assert Vector([1]) != (1,)


@pytest.mark.parametrize("compare", [eq, ne])
def test_element_comparison_errors_propagate(compare):
    with pytest.raises(ValueError, match="element comparison failed"):
        compare(Vector([BadEquality()]), Vector([object()]))


@pytest.mark.parametrize("compare", [lt, le, gt, ge])
def test_ordering_comparisons_are_not_supported(compare):
    with pytest.raises(TypeError):
        compare(Vector([1]), Vector([2]))


def test_hashing():
    o = object()
    assert hash(Vector([o, o])) == hash(Vector([o, o]))
    assert hash(Vector()) == hash(Vector([]))
    assert hash(Vector([1, 2])) == hash(Vector([1]).push_back(2))
    assert hash(Vector([1, 2])) != hash(Vector([2, 1]))
    assert hash(Vector([o])) != hash(Vector([o, o]))


def test_unhashable_element():
    with pytest.raises(TypeError, match="Unhashable type at 1 element"):
        hash(Vector([1, []]))


def test_repr():
    assert repr(Vector()) == "Vector([])"
    assert repr(Vector([1, "a", int])) == "Vector([1, 'a', <class 'int'>])"


def test_repr_failure():
    class BadRepr:
        def __repr__(self):
            raise ValueError("repr failed")

    assert repr(Vector([1, BadRepr()])) == "Vector([1, <repr failed>])"


def test_pickle():
    for v in Vector(), Vector([1, 2, 3, 4]):
        assert pickle.loads(pickle.dumps(v)) == v


OPERATIONS = st.tuples(
    st.sampled_from(["push_back", "drop_last", "set"]),
    # Which version to change: usually the newest, sometimes any other
    st.just(-1) | st.just(-1) | st.integers(0, 50),
    # Where to set
    st.integers(),
)
BOUNDS = st.none() | st.integers(-40, 40) | st.integers(-33000, 33000)
STEPS = st.none() | st.integers(1, 2000) | st.integers(-2000, -1)


# Each thread runs every example, which takes over a minute with 10 threads.
@pytest.mark.parallel_threads_limit(2)
@settings(deadline=None, max_examples=1000)
@given(
    length=st.sampled_from(BOUNDARY_LENGTHS) | st.integers(0, 2000),
    # A plain st.lists would rarely be longer than 10
    operations=st.integers(0, 50).flatmap(
        lambda n: st.lists(OPERATIONS, min_size=n, max_size=n),
    ),
    slices=st.lists(
        st.builds(slice, BOUNDS, BOUNDS, STEPS),
        min_size=1,
        max_size=3,
    ),
    position=st.integers(),
)
def test_behaves_like_a_list(length, operations, slices, position):
    elements = list(range(length))
    versions = [(Vector(elements), elements)]

    for n, (operation, base, index) in enumerate(operations):
        v, expected = versions[base % len(versions)]
        # Unique, so that writing to the wrong place is always noticed.
        value = f"operation {n}"
        expected = expected.copy()
        touched = -1

        if operation == "push_back":
            v = v.push_back(value)
            expected.append(value)
        elif not expected:
            with pytest.raises(IndexError):
                v.drop_last() if operation == "drop_last" else v.set(0, value)
        elif operation == "drop_last":
            v = v.drop_last()
            expected.pop()
        else:
            # Anything from -length up to and including length - 1
            touched = index % (2 * len(expected)) - len(expected)
            v = v.set(touched, value)
            expected[touched] = value

        versions.append((v, expected))
        assert len(v) == len(expected)
        if expected:
            assert v[touched] == expected[touched]
        else:
            with pytest.raises(IndexError):
                v[touched]

    v, expected = versions[-1]
    assert [v[i] for i in range(len(v))] == expected
    assert list(reversed(v)) == expected[::-1]
    for each in slices:
        assert list(v[each]) == expected[each]
    if expected:
        value = expected[position % len(expected)]
        assert v.index(value) == expected.index(value)

    rebuilt = Vector(expected)
    assert v == rebuilt
    assert hash(v) == hash(rebuilt)

    for version, elements in versions:
        assert list(version) == elements
