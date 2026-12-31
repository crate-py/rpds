"""
Compare Vector with a list, using random operations.

This is separate from the other Vector tests because Hypothesis isn't
installed when testing wheels for Android and Emscripten.
"""

import pytest

from rpds import Vector

pytest.importorskip("hypothesis")

from hypothesis import given, settings, strategies as st

#: Lengths around which the underlying tree changes shape.
BOUNDARY_LENGTHS = [
    *[0, 1, 31, 32, 33],
    *[1023, 1024, 1025, 1056, 1057],
    *[32768, 32769],
]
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
