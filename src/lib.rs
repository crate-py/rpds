use pyo3::exceptions::{PyIndexError, PyTypeError, PyValueError};
use pyo3::pyclass::CompareOp;
use pyo3::types::{
    PyBool, PyDict, PyFrozenSet, PyIterator, PySet, PySlice, PySliceMethods, PyTuple, PyType,
};
use pyo3::{exceptions::PyKeyError, types::PyMapping, types::PyTupleMethods};
use pyo3::{prelude::*, BoundObject, PyTypeInfo};
use rpds::{
    HashTrieMap, HashTrieMapSync, HashTrieSet, HashTrieSetSync, List, ListSync, Queue, QueueSync,
    Stack, StackSync, Vector, VectorSync,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

fn hash_shuffle_bits(h: usize) -> usize {
    ((h ^ 89869747) ^ (h << 16)).wrapping_mul(3644798167)
}

fn py_eq(left: &Py<PyAny>, right: &Py<PyAny>, py: Python<'_>) -> PyResult<bool> {
    py_eq_bound(left, right.bind(py), py)
}

fn py_eq_bound(left: &Py<PyAny>, right: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<bool> {
    if left.as_ptr() == right.as_ptr() {
        return Ok(true);
    }
    // Delegate to PyObject_RichCompareBool so both CPython and PyPy apply
    // Python container identity semantics (including PyPy's value identity for
    // floats/ints where cpyext may allocate distinct PyObject* proxies) before
    // invoking __eq__.
    match unsafe {
        pyo3::ffi::PyObject_RichCompareBool(left.as_ptr(), right.as_ptr(), pyo3::ffi::Py_EQ)
    } {
        1 => Ok(true),
        0 => Ok(false),
        _ => Err(PyErr::fetch(py)),
    }
}

fn richcmp_eq(
    op: CompareOp,
    py: Python<'_>,
    eq: impl FnOnce() -> PyResult<bool>,
) -> PyResult<Py<PyAny>> {
    let negate = match op {
        CompareOp::Eq => false,
        CompareOp::Ne => true,
        _ => return Ok(py.NotImplemented()),
    };
    Ok(PyBool::new(py, eq()? ^ negate).into_any().unbind())
}

fn seq_eq<'a>(
    left_len: usize,
    right_len: usize,
    left: impl Iterator<Item = &'a Py<PyAny>>,
    right: impl Iterator<Item = &'a Py<PyAny>>,
    py: Python<'_>,
) -> PyResult<bool> {
    if left_len != right_len {
        return Ok(false);
    }
    if left_len == 0 {
        return Ok(true);
    }
    for (a, b) in left.zip(right) {
        if !py_eq(a, b, py)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn is_py_set(other: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<bool> {
    Ok(other.is_instance_of::<PySet>()
        || other.is_instance_of::<PyFrozenSet>()
        || other.is_instance(&PyModule::import(py, "collections.abc")?.getattr("Set")?)?)
}

fn set_richcmp(
    op: CompareOp,
    self_size: usize,
    other_size: usize,
    py: Python<'_>,
    self_subset_other: impl FnOnce() -> PyResult<bool>,
    other_subset_self: impl FnOnce() -> PyResult<bool>,
) -> PyResult<Py<PyAny>> {
    let result = match op {
        CompareOp::Eq => self_size == other_size && (self_size == 0 || other_subset_self()?),
        CompareOp::Ne => self_size != other_size || (self_size != 0 && !other_subset_self()?),
        CompareOp::Lt => self_size < other_size && (self_size == 0 || self_subset_other()?),
        CompareOp::Le => self_size <= other_size && (self_size == 0 || self_subset_other()?),
        CompareOp::Gt => self_size > other_size && (other_size == 0 || other_subset_self()?),
        CompareOp::Ge => self_size >= other_size && (other_size == 0 || other_subset_self()?),
    };
    Ok(PyBool::new(py, result).into_any().unbind())
}

fn catch_key_err<T>(f: impl FnOnce() -> T) -> PyResult<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(value) => Ok(value),
        Err(payload) => match payload.downcast::<PyErr>() {
            Ok(err) => Err(*err),
            Err(payload) => std::panic::resume_unwind(payload),
        },
    }
}

fn try_catch_key_err<T>(f: impl FnOnce() -> PyResult<T>) -> PyResult<T> {
    catch_key_err(f)?
}

#[derive(Debug)]
struct Key {
    hash: isize,
    inner: Py<PyAny>,
}

impl<'py> IntoPyObject<'py> for Key {
    type Target = PyAny;
    type Output = Bound<'py, Self::Target>;
    type Error = std::convert::Infallible;

    fn into_pyobject(self, py: Python<'py>) -> Result<Self::Output, Self::Error> {
        Ok(self.inner.into_bound(py))
    }
}

impl<'a, 'py> IntoPyObject<'py> for &'a Key {
    type Target = PyAny;
    type Output = Borrowed<'a, 'py, Self::Target>;
    type Error = std::convert::Infallible;

    fn into_pyobject(self, py: Python<'py>) -> Result<Self::Output, Self::Error> {
        Ok(self.inner.bind_borrowed(py))
    }
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_isize(self.hash);
    }
}

impl Eq for Key {}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        if self.inner.is(&other.inner) {
            return true;
        }
        if self.hash != other.hash {
            return false;
        }
        Python::attach(|py| match py_eq(&self.inner, &other.inner, py) {
            Ok(equal) => equal,
            Err(err) => std::panic::resume_unwind(Box::new(err)),
        })
    }
}

impl Key {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        Key {
            hash: self.hash,
            inner: self.inner.clone_ref(py),
        }
    }
}

impl<'py> FromPyObject<'_, 'py> for Key {
    type Error = PyErr;

    fn extract(ob: Borrowed<'_, 'py, PyAny>) -> Result<Self, Self::Error> {
        Ok(Key {
            hash: ob.hash()?,
            inner: ob.unbind(),
        })
    }
}

#[repr(transparent)]
#[pyclass(name = "HashTrieMap", module = "rpds", frozen, mapping)]
struct HashTrieMapPy {
    inner: HashTrieMapSync<Key, Py<PyAny>>,
}

impl HashTrieMapPy {
    fn eq_map(&self, other: &Self, py: Python<'_>) -> PyResult<bool> {
        if self.inner.ptr_eq(&other.inner) {
            return Ok(true);
        }
        let size = self.inner.size();
        if size != other.inner.size() {
            return Ok(false);
        }
        if size == 0 {
            return Ok(true);
        }
        try_catch_key_err(|| {
            for (key, value) in self.inner.iter() {
                let Some(other_value) = other.inner.get(key) else {
                    return Ok(false);
                };
                if !py_eq(value, other_value, py)? {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }
}

impl From<HashTrieMapSync<Key, Py<PyAny>>> for HashTrieMapPy {
    fn from(map: HashTrieMapSync<Key, Py<PyAny>>) -> Self {
        HashTrieMapPy { inner: map }
    }
}

fn insert_map_entries(
    inner: &mut HashTrieMapSync<Key, Py<PyAny>>,
    ob: Borrowed<'_, '_, PyAny>,
) -> PyResult<()> {
    if let Ok(map) = ob.cast::<HashTrieMapPy>() {
        let other = &map.get().inner;
        if inner.is_empty() {
            *inner = other.clone();
        } else if !inner.ptr_eq(other) {
            for (k, v) in other {
                inner.insert_mut(k.clone_ref(ob.py()), v.clone_ref(ob.py()));
            }
        }
    } else if let Ok(mapping) = ob.cast::<PyMapping>() {
        for each in mapping.items()?.iter() {
            let (k, v): (Key, Py<PyAny>) = each.extract()?;
            inner.insert_mut(k, v);
        }
    } else {
        for each in ob.try_iter()? {
            let (k, v): (Key, Py<PyAny>) = each?.extract()?;
            inner.insert_mut(k, v);
        }
    }
    Ok(())
}

impl<'py> FromPyObject<'_, 'py> for HashTrieMapPy {
    type Error = PyErr;

    fn extract(ob: Borrowed<'_, 'py, PyAny>) -> Result<Self, Self::Error> {
        if let Ok(map) = ob.cast::<HashTrieMapPy>() {
            return Ok(HashTrieMapPy {
                inner: map.get().inner.clone(),
            });
        }
        try_catch_key_err(|| {
            let mut ret = HashTrieMap::new_sync();
            insert_map_entries(&mut ret, ob)?;
            Ok(HashTrieMapPy { inner: ret })
        })
    }
}

type PickledTypeWithVec<'a> = (Bound<'a, PyType>, (Vec<(Key, Py<PyAny>)>,));

#[pymethods]
impl HashTrieMapPy {
    #[new]
    #[pyo3(signature = (value=None, ** kwds))]
    fn init(value: Option<HashTrieMapPy>, kwds: Option<&Bound<'_, PyDict>>) -> PyResult<Self> {
        let mut map: HashTrieMapPy;
        if let Some(value) = value {
            map = value;
        } else {
            map = HashTrieMapPy {
                inner: HashTrieMap::new_sync(),
            };
        }
        if let Some(kwds) = kwds {
            try_catch_key_err(|| {
                for (k, v) in kwds {
                    map.inner
                        .insert_mut(Key::extract(k.as_borrowed())?, v.into());
                }
                Ok(())
            })?;
        }
        Ok(map)
    }

    fn __contains__(&self, key: Key) -> PyResult<bool> {
        catch_key_err(|| self.inner.contains_key(&key))
    }

    fn __iter__(slf: PyRef<'_, Self>) -> KeysIterator {
        KeysIterator {
            inner: slf.inner.clone(),
        }
    }

    fn __getitem__(&self, key: Key, py: Python) -> PyResult<Py<PyAny>> {
        match catch_key_err(|| self.inner.get(&key))? {
            Some(value) => Ok(value.clone_ref(py)),
            None => Err(PyKeyError::new_err(key)),
        }
    }

    fn __len__(&self) -> usize {
        self.inner.size()
    }

    fn __repr__(&self, py: Python) -> String {
        let contents = self.inner.into_iter().map(|(k, v)| {
            format!(
                "{}: {}",
                k.inner
                    .call_method0(py, "__repr__")
                    .and_then(|r| r.extract(py))
                    .unwrap_or("<repr error>".to_owned()),
                v.call_method0(py, "__repr__")
                    .and_then(|r| r.extract(py))
                    .unwrap_or("<repr error>".to_owned())
            )
        });
        format!(
            "HashTrieMap({{{}}})",
            contents.collect::<Vec<_>>().join(", ")
        )
    }

    fn __richcmp__(&self, other: &Self, op: CompareOp, py: Python<'_>) -> PyResult<Py<PyAny>> {
        richcmp_eq(op, py, || self.eq_map(other, py))
    }

    fn __hash__(&self, py: Python) -> PyResult<isize> {
        // modified from https://github.com/python/cpython/blob/d69529d31ccd1510843cfac1ab53bb8cb027541f/Objects/setobject.c#L715

        let mut hash_val = self
            .inner
            .iter()
            .map(|(key, val)| {
                let mut hasher = DefaultHasher::new();
                let val_bound = val.bind(py);

                let key_hash = key.hash;
                let val_hash = val_bound.hash().map_err(|_| {
                    PyTypeError::new_err(format!(
                        "Unhashable type in HashTrieMap of key {}: {}",
                        key.inner
                            .bind(py)
                            .repr()
                            .and_then(|r| r.extract())
                            .unwrap_or("<repr> error".to_string()),
                        val_bound
                            .repr()
                            .and_then(|r| r.extract())
                            .unwrap_or("<repr> error".to_string())
                    ))
                })?;

                hasher.write_isize(key_hash);
                hasher.write_isize(val_hash);

                Ok(hasher.finish() as usize)
            })
            .try_fold(0, |acc: usize, x: PyResult<usize>| {
                PyResult::<usize>::Ok(acc ^ hash_shuffle_bits(x?))
            })?;

        // factor in the number of entries in the collection
        hash_val ^= self.inner.size().wrapping_add(1).wrapping_mul(1927868237);

        // dispense patterns in the hash value
        hash_val ^= (hash_val >> 11) ^ (hash_val >> 25);
        hash_val = hash_val.wrapping_mul(69069).wrapping_add(907133923);

        Ok(hash_val as isize)
    }

    fn __reduce__(slf: PyRef<'_, Self>) -> PickledTypeWithVec<'_> {
        (
            HashTrieMapPy::type_object(slf.py()),
            (slf.inner
                .iter()
                .map(|(k, v)| (k.clone_ref(slf.py()), v.clone_ref(slf.py())))
                .collect(),),
        )
    }

    #[classmethod]
    fn convert(
        _cls: &Bound<'_, PyType>,
        value: Bound<'_, PyAny>,
        py: Python,
    ) -> PyResult<Py<PyAny>> {
        if value.is_instance_of::<HashTrieMapPy>() {
            Ok(value.unbind())
        } else {
            HashTrieMapPy::extract(value.as_borrowed())?
                .into_pyobject(py)
                .map(BoundObject::into_any)
                .map(BoundObject::unbind)
        }
    }

    #[classmethod]
    #[pyo3(signature = (keys, val=None))]
    fn fromkeys(
        _cls: &Bound<'_, PyType>,
        keys: &Bound<'_, PyAny>,
        val: Option<&Bound<'_, PyAny>>,
        py: Python,
    ) -> PyResult<HashTrieMapPy> {
        try_catch_key_err(|| {
            let mut inner = HashTrieMap::new_sync();
            let none = py.None().into_bound(py);
            let value = val.unwrap_or(&none);
            for each in keys.try_iter()? {
                let key = Key::extract(each?.as_borrowed())?;
                inner.insert_mut(key, value.clone().unbind());
            }
            Ok(HashTrieMapPy { inner })
        })
    }

    #[pyo3(signature = (key, default=None))]
    fn get(&self, key: Key, default: Option<Py<PyAny>>, py: Python) -> PyResult<Option<Py<PyAny>>> {
        if let Some(value) = catch_key_err(|| self.inner.get(&key))? {
            Ok(Some(value.clone_ref(py)))
        } else {
            Ok(default)
        }
    }

    fn keys(&self) -> KeysView {
        KeysView {
            inner: self.inner.clone(),
        }
    }

    fn values(&self) -> ValuesView {
        ValuesView {
            inner: self.inner.clone(),
        }
    }

    fn items(&self) -> ItemsView {
        ItemsView {
            inner: self.inner.clone(),
        }
    }

    fn discard(&self, key: Key) -> PyResult<HashTrieMapPy> {
        catch_key_err(|| {
            let mut inner = self.inner.clone();
            inner.remove_mut(&key);
            HashTrieMapPy { inner }
        })
    }

    fn insert(&self, key: Key, value: Bound<'_, PyAny>) -> PyResult<HashTrieMapPy> {
        catch_key_err(|| HashTrieMapPy {
            inner: self.inner.insert(key, value.unbind()),
        })
    }

    fn remove(&self, key: Key) -> PyResult<HashTrieMapPy> {
        try_catch_key_err(|| {
            let mut inner = self.inner.clone();
            if inner.remove_mut(&key) {
                Ok(HashTrieMapPy { inner })
            } else {
                Err(PyKeyError::new_err(key))
            }
        })
    }

    #[pyo3(signature = (*maps, **kwds))]
    fn update(
        &self,
        maps: &Bound<'_, PyTuple>,
        kwds: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<HashTrieMapPy> {
        try_catch_key_err(|| {
            let mut inner = self.inner.clone();
            for value in maps {
                insert_map_entries(&mut inner, value.as_borrowed())?;
            }
            if let Some(kwds) = kwds {
                for (k, v) in kwds {
                    inner.insert_mut(Key::extract(k.as_borrowed())?, v.unbind());
                }
            }
            Ok(HashTrieMapPy { inner })
        })
    }
}

#[pyclass(module = "rpds")]
struct KeysIterator {
    inner: HashTrieMapSync<Key, Py<PyAny>>,
}

#[pymethods]
impl KeysIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(mut slf: PyRefMut<'_, Self>) -> PyResult<Option<Key>> {
        let Some(first) = slf.inner.keys().next() else {
            return Ok(None);
        };
        let first = first.clone_ref(slf.py());
        let next = catch_key_err(|| slf.inner.remove(&first))?;
        slf.inner = next;
        Ok(Some(first))
    }
}

#[pyclass(module = "rpds")]
struct ValuesIterator {
    inner: HashTrieMapSync<Key, Py<PyAny>>,
}

#[pymethods]
impl ValuesIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(mut slf: PyRefMut<'_, Self>) -> PyResult<Option<Py<PyAny>>> {
        let Some((key, value)) = slf.inner.iter().next() else {
            return Ok(None);
        };
        let value = value.clone_ref(slf.py());
        let next = catch_key_err(|| slf.inner.remove(key))?;
        slf.inner = next;
        Ok(Some(value))
    }
}

#[pyclass(module = "rpds")]
struct ItemsIterator {
    inner: HashTrieMapSync<Key, Py<PyAny>>,
}

#[pymethods]
impl ItemsIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(mut slf: PyRefMut<'_, Self>) -> PyResult<Option<(Key, Py<PyAny>)>> {
        let Some((key, value)) = slf.inner.iter().next() else {
            return Ok(None);
        };
        let key_copy = key.clone_ref(slf.py());
        let value = value.clone_ref(slf.py());
        let next = catch_key_err(|| slf.inner.remove(key))?;
        slf.inner = next;
        Ok(Some((key_copy, value)))
    }
}

#[pyclass(module = "rpds", frozen)]
struct KeysView {
    inner: HashTrieMapSync<Key, Py<PyAny>>,
}

#[pymethods]
impl KeysView {
    fn __contains__(&self, key: Key) -> PyResult<bool> {
        catch_key_err(|| self.inner.contains_key(&key))
    }

    fn __richcmp__(
        &self,
        other: &Bound<'_, PyAny>,
        op: CompareOp,
        py: Python<'_>,
    ) -> PyResult<Py<PyAny>> {
        if let Ok(other) = other.cast::<KeysView>() {
            let other = other.get();
            if self.inner.ptr_eq(&other.inner) {
                let result = matches!(op, CompareOp::Eq | CompareOp::Le | CompareOp::Ge);
                return Ok(PyBool::new(py, result).into_any().unbind());
            }
            return set_richcmp(
                op,
                self.inner.size(),
                other.inner.size(),
                py,
                || catch_key_err(|| self.inner.keys().all(|key| other.inner.contains_key(key))),
                || catch_key_err(|| other.inner.keys().all(|key| self.inner.contains_key(key))),
            );
        }
        if let Ok(other) = other.cast::<HashTrieSetPy>() {
            let other = other.get();
            return set_richcmp(
                op,
                self.inner.size(),
                other.inner.size(),
                py,
                || catch_key_err(|| self.inner.keys().all(|key| other.inner.contains(key))),
                || catch_key_err(|| other.inner.iter().all(|key| self.inner.contains_key(key))),
            );
        }
        if !is_py_set(other, py)? {
            return Ok(py.NotImplemented());
        }
        set_richcmp(
            op,
            self.inner.size(),
            other.len()?,
            py,
            || {
                for each in self.inner.keys() {
                    if !other.contains(each.inner.bind(py))? {
                        return Ok(false);
                    }
                }
                Ok(true)
            },
            || {
                try_catch_key_err(|| {
                    for each in other.try_iter()? {
                        if !self.inner.contains_key(&Key::extract(each?.as_borrowed())?) {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                })
            },
        )
    }

    fn __iter__(slf: PyRef<'_, Self>) -> KeysIterator {
        KeysIterator {
            inner: slf.inner.clone(),
        }
    }

    fn __len__(slf: PyRef<'_, Self>) -> usize {
        slf.inner.size()
    }

    fn __and__(slf: PyRef<'_, Self>, other: &Bound<'_, PyAny>) -> PyResult<HashTrieSetPy> {
        KeysView::intersection(slf, other)
    }

    fn __or__(slf: PyRef<'_, Self>, other: &Bound<'_, PyAny>, py: Python) -> PyResult<KeysView> {
        KeysView::union(slf, other, py)
    }

    fn __repr__(&self, py: Python) -> PyResult<String> {
        let contents = self.inner.into_iter().map(|(k, _)| {
            Ok(k.clone_ref(py)
                .inner
                .into_pyobject(py)?
                .call_method0("__repr__")
                .and_then(|r| r.extract())
                .unwrap_or("<repr failed>".to_owned()))
        });
        let contents = contents.collect::<Result<Vec<_>, PyErr>>()?;
        Ok(format!("keys_view({{{}}})", contents.join(", ")))
    }

    fn intersection(slf: PyRef<'_, Self>, other: &Bound<'_, PyAny>) -> PyResult<HashTrieSetPy> {
        // TODO: iterate over the shorter one if it's got a length
        try_catch_key_err(|| {
            let mut inner = HashTrieSet::new_sync();
            for each in other.try_iter()? {
                let key = Key::extract(each?.as_borrowed())?;
                if slf.inner.contains_key(&key) {
                    inner.insert_mut(key);
                }
            }
            Ok(HashTrieSetPy { inner })
        })
    }

    fn union(slf: PyRef<'_, Self>, other: &Bound<'_, PyAny>, py: Python) -> PyResult<KeysView> {
        // There doesn't seem to be a low-effort way to get a HashTrieSet out of a map,
        // so we just keep our map and add values we'll ignore.
        try_catch_key_err(|| {
            let mut inner = slf.inner.clone();
            for each in other.try_iter()? {
                inner.insert_mut(Key::extract(each?.as_borrowed())?, py.None());
            }
            Ok(KeysView { inner })
        })
    }
}

#[pyclass(module = "rpds", frozen)]
struct ValuesView {
    inner: HashTrieMapSync<Key, Py<PyAny>>,
}

#[pymethods]
impl ValuesView {
    fn __iter__(slf: PyRef<'_, Self>) -> ValuesIterator {
        ValuesIterator {
            inner: slf.inner.clone(),
        }
    }

    fn __len__(slf: PyRef<'_, Self>) -> usize {
        slf.inner.size()
    }

    fn __repr__(&self, py: Python) -> PyResult<String> {
        let contents = self.inner.into_iter().map(|(_, v)| {
            Ok(v.into_pyobject(py)?
                .call_method0("__repr__")
                .and_then(|r| r.extract())
                .unwrap_or("<repr failed>".to_owned()))
        });
        let contents = contents.collect::<Result<Vec<_>, PyErr>>()?;
        Ok(format!("values_view([{}])", contents.join(", ")))
    }
}

#[pyclass(module = "rpds", frozen)]
struct ItemsView {
    inner: HashTrieMapSync<Key, Py<PyAny>>,
}

impl ItemsView {
    fn contains_item(&self, item: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<bool> {
        let Ok(pair) = item.cast::<PyTuple>() else {
            return Ok(false);
        };
        if pair.len() != 2 {
            return Ok(false);
        }
        let key = Key::extract(pair.get_item(0)?.as_borrowed())?;
        if let Some(value) = catch_key_err(|| self.inner.get(&key))? {
            return py_eq_bound(value, &pair.get_item(1)?, py);
        }
        Ok(false)
    }
}

#[pymethods]
impl ItemsView {
    fn __contains__(&self, item: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<bool> {
        self.contains_item(item, py)
    }

    fn __iter__(slf: PyRef<'_, Self>) -> ItemsIterator {
        ItemsIterator {
            inner: slf.inner.clone(),
        }
    }

    fn __len__(&self) -> usize {
        self.inner.size()
    }

    fn __richcmp__(
        &self,
        other: &Bound<'_, PyAny>,
        op: CompareOp,
        py: Python<'_>,
    ) -> PyResult<Py<PyAny>> {
        if let Ok(other) = other.cast::<ItemsView>() {
            let other = other.get();
            if self.inner.ptr_eq(&other.inner) {
                let result = matches!(op, CompareOp::Eq | CompareOp::Le | CompareOp::Ge);
                return Ok(PyBool::new(py, result).into_any().unbind());
            }
            return set_richcmp(
                op,
                self.inner.size(),
                other.inner.size(),
                py,
                || {
                    try_catch_key_err(|| {
                        for (key, value) in self.inner.iter() {
                            let Some(other_value) = other.inner.get(key) else {
                                return Ok(false);
                            };
                            if !py_eq(value, other_value, py)? {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    })
                },
                || {
                    try_catch_key_err(|| {
                        for (key, value) in other.inner.iter() {
                            let Some(self_value) = self.inner.get(key) else {
                                return Ok(false);
                            };
                            if !py_eq(self_value, value, py)? {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    })
                },
            );
        }
        if !is_py_set(other, py)? {
            return Ok(py.NotImplemented());
        }
        set_richcmp(
            op,
            self.inner.size(),
            other.len()?,
            py,
            || {
                for (k, v) in self.inner.iter() {
                    let pair = PyTuple::new(py, [k.inner.bind(py), v.bind(py)])?;
                    if !other.contains(pair)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            },
            || {
                for each in other.try_iter()? {
                    if !self.contains_item(&each?, py)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            },
        )
    }

    fn __repr__(&self, py: Python) -> PyResult<String> {
        let contents = self.inner.into_iter().map(|(k, v)| {
            let tuple = PyTuple::new(py, [k.inner.clone_ref(py), v.clone_ref(py)])?;
            Ok(format!("{:?}", tuple))
        });
        let contents = contents.collect::<Result<Vec<_>, PyErr>>()?;
        Ok(format!("items_view([{}])", contents.join(", ")))
    }

    fn __and__(&self, other: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<HashTrieSetPy> {
        self.intersection(other, py)
    }

    fn __or__(&self, other: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<HashTrieSetPy> {
        self.union(other, py)
    }

    fn intersection(&self, other: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<HashTrieSetPy> {
        // TODO: iterate over the shorter one if it's got a length
        try_catch_key_err(|| {
            let mut inner = HashTrieSet::new_sync();
            for each in other.try_iter()? {
                let kv = each?;
                if self.contains_item(&kv, py)? {
                    inner.insert_mut(Key::extract(kv.as_borrowed())?);
                }
            }
            Ok(HashTrieSetPy { inner })
        })
    }

    fn union(&self, other: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<HashTrieSetPy> {
        // TODO: this is very inefficient, but again can't seem to get a HashTrieSet out of ourself
        try_catch_key_err(|| {
            let mut inner = HashTrieSet::new_sync();
            for (k, v) in self.inner.iter() {
                let pair = PyTuple::new(py, [k.inner.clone_ref(py), v.clone_ref(py)])?;
                inner.insert_mut(Key::extract(pair.as_any().as_borrowed())?);
            }
            for each in other.try_iter()? {
                inner.insert_mut(Key::extract(each?.as_borrowed())?);
            }
            Ok(HashTrieSetPy { inner })
        })
    }
}

#[repr(transparent)]
#[pyclass(name = "HashTrieSet", module = "rpds", frozen)]
struct HashTrieSetPy {
    inner: HashTrieSetSync<Key>,
}

impl<'py> FromPyObject<'_, 'py> for HashTrieSetPy {
    type Error = PyErr;

    fn extract(ob: Borrowed<'_, 'py, PyAny>) -> Result<Self, Self::Error> {
        if let Ok(set) = ob.cast::<HashTrieSetPy>() {
            return Ok(HashTrieSetPy {
                inner: set.get().inner.clone(),
            });
        }
        try_catch_key_err(|| {
            let mut ret = HashTrieSet::new_sync();
            for each in ob.try_iter()? {
                let k: Key = each?.extract()?;
                ret.insert_mut(k);
            }
            Ok(HashTrieSetPy { inner: ret })
        })
    }
}

#[pymethods]
impl HashTrieSetPy {
    #[new]
    #[pyo3(signature = (value=None))]
    fn init(value: Option<HashTrieSetPy>) -> Self {
        if let Some(value) = value {
            value
        } else {
            HashTrieSetPy {
                inner: HashTrieSet::new_sync(),
            }
        }
    }

    fn __contains__(&self, key: Key) -> PyResult<bool> {
        catch_key_err(|| self.inner.contains(&key))
    }

    fn __and__(&self, other: &Self, py: Python) -> PyResult<Self> {
        self.intersection(other, py)
    }

    fn __or__(&self, other: &Self, py: Python) -> PyResult<Self> {
        self.union(other, py)
    }

    fn __sub__(&self, other: &Self) -> PyResult<Self> {
        self.difference(other)
    }

    fn __xor__(&self, other: &Self, py: Python) -> PyResult<Self> {
        self.symmetric_difference(other, py)
    }

    fn __iter__(slf: PyRef<'_, Self>) -> SetIterator {
        SetIterator {
            inner: slf.inner.clone(),
        }
    }

    fn __len__(&self) -> usize {
        self.inner.size()
    }

    fn __repr__(&self, py: Python) -> PyResult<String> {
        let contents = self.inner.into_iter().map(|k| {
            Ok(k.clone_ref(py)
                .into_pyobject(py)?
                .call_method0("__repr__")
                .and_then(|r| r.extract())
                .unwrap_or("<repr failed>".to_owned()))
        });
        let contents = contents.collect::<Result<Vec<_>, PyErr>>()?;
        Ok(format!("HashTrieSet({{{}}})", contents.join(", ")))
    }

    fn __richcmp__(
        &self,
        other: &Bound<'_, PyAny>,
        op: CompareOp,
        py: Python<'_>,
    ) -> PyResult<Py<PyAny>> {
        if let Ok(other) = other.cast::<HashTrieSetPy>() {
            let other = other.get();
            if self.inner.ptr_eq(&other.inner) {
                let result = matches!(op, CompareOp::Eq | CompareOp::Le | CompareOp::Ge);
                return Ok(PyBool::new(py, result).into_any().unbind());
            }
            return set_richcmp(
                op,
                self.inner.size(),
                other.inner.size(),
                py,
                || catch_key_err(|| self.inner.iter().all(|key| other.inner.contains(key))),
                || catch_key_err(|| other.inner.iter().all(|key| self.inner.contains(key))),
            );
        }
        if !is_py_set(other, py)? {
            return Ok(py.NotImplemented());
        }
        set_richcmp(
            op,
            self.inner.size(),
            other.len()?,
            py,
            || {
                for each in self.inner.iter() {
                    if !other.contains(each.inner.bind(py))? {
                        return Ok(false);
                    }
                }
                Ok(true)
            },
            || {
                try_catch_key_err(|| {
                    for each in other.try_iter()? {
                        if !self.inner.contains(&Key::extract(each?.as_borrowed())?) {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                })
            },
        )
    }

    fn __hash__(&self) -> PyResult<isize> {
        // modified from https://github.com/python/cpython/blob/d69529d31ccd1510843cfac1ab53bb8cb027541f/Objects/setobject.c#L715

        let mut hash_val = self
            .inner
            .iter()
            .map(|k| k.hash as usize)
            .fold(0, |acc: usize, x: usize| acc ^ hash_shuffle_bits(x));

        // factor in the number of entries in the collection
        hash_val ^= self.inner.size().wrapping_add(1).wrapping_mul(1927868237);

        // dispense patterns in the hash value
        hash_val ^= (hash_val >> 11) ^ (hash_val >> 25);
        hash_val = hash_val.wrapping_mul(69069).wrapping_add(907133923);

        Ok(hash_val as isize)
    }

    fn __reduce__(slf: PyRef<'_, Self>) -> (Bound<'_, PyType>, (Vec<Key>,)) {
        (
            HashTrieSetPy::type_object(slf.py()),
            (slf.inner.iter().map(|e| e.clone_ref(slf.py())).collect(),),
        )
    }

    fn insert(&self, value: Key) -> PyResult<HashTrieSetPy> {
        catch_key_err(|| HashTrieSetPy {
            inner: self.inner.insert(value),
        })
    }

    fn discard(&self, value: Key) -> PyResult<HashTrieSetPy> {
        catch_key_err(|| {
            let mut inner = self.inner.clone();
            inner.remove_mut(&value);
            HashTrieSetPy { inner }
        })
    }

    fn remove(&self, value: Key) -> PyResult<HashTrieSetPy> {
        try_catch_key_err(|| {
            let mut inner = self.inner.clone();
            if inner.remove_mut(&value) {
                Ok(HashTrieSetPy { inner })
            } else {
                Err(PyKeyError::new_err(value))
            }
        })
    }

    fn difference(&self, other: &Self) -> PyResult<HashTrieSetPy> {
        if self.inner.is_empty() || self.inner.ptr_eq(&other.inner) {
            return Ok(HashTrieSetPy {
                inner: HashTrieSet::new_sync(),
            });
        }
        if other.inner.is_empty() {
            return Ok(HashTrieSetPy {
                inner: self.inner.clone(),
            });
        }
        catch_key_err(|| {
            let mut inner = self.inner.clone();
            for value in other.inner.iter() {
                inner.remove_mut(value);
            }
            HashTrieSetPy { inner }
        })
    }

    fn intersection(&self, other: &Self, py: Python) -> PyResult<HashTrieSetPy> {
        if self.inner.ptr_eq(&other.inner) {
            return Ok(HashTrieSetPy {
                inner: self.inner.clone(),
            });
        }
        if self.inner.is_empty() || other.inner.is_empty() {
            return Ok(HashTrieSetPy {
                inner: HashTrieSet::new_sync(),
            });
        }
        catch_key_err(|| {
            let mut inner: HashTrieSetSync<Key> = HashTrieSet::new_sync();
            let larger: &HashTrieSetSync<Key>;
            let iter;
            if self.inner.size() > other.inner.size() {
                larger = &self.inner;
                iter = other.inner.iter();
            } else {
                larger = &other.inner;
                iter = self.inner.iter();
            }
            for value in iter {
                if larger.contains(value) {
                    inner.insert_mut(value.clone_ref(py));
                }
            }
            HashTrieSetPy { inner }
        })
    }

    fn symmetric_difference(&self, other: &Self, py: Python) -> PyResult<HashTrieSetPy> {
        if self.inner.ptr_eq(&other.inner) {
            return Ok(HashTrieSetPy {
                inner: HashTrieSet::new_sync(),
            });
        }
        if self.inner.is_empty() {
            return Ok(HashTrieSetPy {
                inner: other.inner.clone(),
            });
        }
        if other.inner.is_empty() {
            return Ok(HashTrieSetPy {
                inner: self.inner.clone(),
            });
        }
        catch_key_err(|| {
            let mut inner: HashTrieSetSync<Key>;
            let iter;
            if self.inner.size() > other.inner.size() {
                inner = self.inner.clone();
                iter = other.inner.iter();
            } else {
                inner = other.inner.clone();
                iter = self.inner.iter();
            }
            for value in iter {
                if !inner.remove_mut(value) {
                    inner.insert_mut(value.clone_ref(py));
                }
            }
            HashTrieSetPy { inner }
        })
    }

    fn union(&self, other: &Self, py: Python) -> PyResult<HashTrieSetPy> {
        if self.inner.ptr_eq(&other.inner) || other.inner.is_empty() {
            return Ok(HashTrieSetPy {
                inner: self.inner.clone(),
            });
        }
        if self.inner.is_empty() {
            return Ok(HashTrieSetPy {
                inner: other.inner.clone(),
            });
        }
        catch_key_err(|| {
            let mut inner: HashTrieSetSync<Key>;
            let iter;
            if self.inner.size() > other.inner.size() {
                inner = self.inner.clone();
                iter = other.inner.iter();
            } else {
                inner = other.inner.clone();
                iter = self.inner.iter();
            }
            for value in iter {
                inner.insert_mut(value.clone_ref(py));
            }
            HashTrieSetPy { inner }
        })
    }

    #[pyo3(signature = (*iterables))]
    fn update(&self, iterables: Bound<'_, PyTuple>) -> PyResult<HashTrieSetPy> {
        try_catch_key_err(|| {
            let mut inner = self.inner.clone();
            for each in iterables {
                if let Ok(set) = each.cast::<HashTrieSetPy>() {
                    let other = &set.get().inner;
                    if inner.is_empty() {
                        inner = other.clone();
                    } else if !inner.ptr_eq(other) {
                        if other.size() > inner.size() {
                            let mut merged = other.clone();
                            for value in &inner {
                                merged.insert_mut(value.clone_ref(each.py()));
                            }
                            inner = merged;
                        } else {
                            for value in other {
                                inner.insert_mut(value.clone_ref(each.py()));
                            }
                        }
                    }
                } else {
                    for value in each.try_iter()? {
                        inner.insert_mut(Key::extract(value?.as_borrowed())?);
                    }
                }
            }
            Ok(HashTrieSetPy { inner })
        })
    }
}

#[pyclass(module = "rpds")]
struct SetIterator {
    inner: HashTrieSetSync<Key>,
}

#[pymethods]
impl SetIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(mut slf: PyRefMut<'_, Self>) -> PyResult<Option<Key>> {
        let Some(first) = slf.inner.iter().next() else {
            return Ok(None);
        };
        let first = first.clone_ref(slf.py());
        let next = catch_key_err(|| slf.inner.remove(&first))?;
        slf.inner = next;
        Ok(Some(first))
    }
}

#[repr(transparent)]
#[pyclass(name = "List", module = "rpds", frozen, sequence)]
struct ListPy {
    inner: ListSync<Py<PyAny>>,
}

impl From<ListSync<Py<PyAny>>> for ListPy {
    fn from(elements: ListSync<Py<PyAny>>) -> Self {
        ListPy { inner: elements }
    }
}

impl<'py> FromPyObject<'_, 'py> for ListPy {
    type Error = PyErr;

    fn extract(ob: Borrowed<'_, 'py, PyAny>) -> Result<Self, Self::Error> {
        if let Ok(list) = ob.cast::<ListPy>() {
            return Ok(ListPy {
                inner: list.get().inner.clone(),
            });
        }
        let mut ret = List::new_sync();
        let reversed = PyModule::import(ob.py(), "builtins")?.getattr("reversed")?;
        let rob: Bound<'_, PyIterator> = reversed.call1((ob,))?.try_iter()?;
        for each in rob {
            ret.push_front_mut(each?.extract()?);
        }
        Ok(ListPy { inner: ret })
    }
}

#[pymethods]
impl ListPy {
    #[new]
    #[pyo3(signature = (*elements))]
    fn init(elements: &Bound<'_, PyTuple>) -> PyResult<Self> {
        let mut ret: ListPy;
        if elements.len() == 1 {
            ret = elements.get_item(0)?.extract()?;
        } else {
            ret = ListPy {
                inner: List::new_sync(),
            };
            if elements.len() > 1 {
                for each in (0..elements.len()).rev() {
                    ret.inner
                        .push_front_mut(elements.get_item(each)?.extract()?);
                }
            }
        }
        Ok(ret)
    }

    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn __repr__(&self, py: Python) -> PyResult<String> {
        let contents = self.inner.into_iter().map(|k| {
            Ok(k.into_pyobject(py)?
                .call_method0("__repr__")
                .and_then(|r| r.extract())
                .unwrap_or("<repr failed>".to_owned()))
        });
        let contents = contents.collect::<Result<Vec<_>, PyErr>>()?;
        Ok(format!("List([{}])", contents.join(", ")))
    }

    fn __richcmp__(&self, other: &Self, op: CompareOp, py: Python<'_>) -> PyResult<Py<PyAny>> {
        richcmp_eq(op, py, || {
            if std::ptr::eq(self, other) {
                return Ok(true);
            }
            seq_eq(
                self.inner.len(),
                other.inner.len(),
                self.inner.iter(),
                other.inner.iter(),
                py,
            )
        })
    }

    fn __hash__(&self, py: Python) -> PyResult<u64> {
        let mut hasher = DefaultHasher::new();

        self.inner
            .iter()
            .enumerate()
            .try_for_each(|(index, each)| {
                each.bind(py)
                    .hash()
                    .map_err(|_| {
                        PyTypeError::new_err(format!(
                            "Unhashable type at {} element in List: {}",
                            index,
                            each.bind(py)
                                .repr()
                                .and_then(|r| r.extract())
                                .unwrap_or("<repr> error".to_string())
                        ))
                    })
                    .map(|x| hasher.write_isize(x))
            })?;

        Ok(hasher.finish())
    }

    fn __iter__(slf: PyRef<'_, Self>) -> ListIterator {
        ListIterator {
            inner: slf.inner.clone(),
        }
    }

    fn __reversed__(&self) -> ListPy {
        ListPy {
            inner: self.inner.reverse(),
        }
    }

    fn __reduce__(slf: PyRef<'_, Self>) -> (Bound<'_, PyType>, (Vec<Py<PyAny>>,)) {
        (
            ListPy::type_object(slf.py()),
            (slf.inner.iter().map(|e| e.clone_ref(slf.py())).collect(),),
        )
    }

    #[getter]
    fn first(&self) -> PyResult<&Py<PyAny>> {
        self.inner
            .first()
            .ok_or_else(|| PyIndexError::new_err("empty list has no first element"))
    }

    #[getter]
    fn rest(&self) -> ListPy {
        let mut inner = self.inner.clone();
        inner.drop_first_mut();
        ListPy { inner }
    }

    fn push_front(&self, other: Py<PyAny>) -> ListPy {
        ListPy {
            inner: self.inner.push_front(other),
        }
    }

    fn drop_first(&self) -> PyResult<ListPy> {
        if let Some(inner) = self.inner.drop_first() {
            Ok(ListPy { inner })
        } else {
            Err(PyIndexError::new_err("empty list has no first element"))
        }
    }
}

#[pyclass(module = "rpds")]
struct ListIterator {
    inner: ListSync<Py<PyAny>>,
}

#[pymethods]
impl ListIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(mut slf: PyRefMut<'_, Self>) -> Option<Py<PyAny>> {
        let first_op = slf.inner.first()?;
        let first = first_op.clone_ref(slf.py());

        slf.inner = slf.inner.drop_first()?;

        Some(first)
    }
}

#[repr(transparent)]
#[pyclass(name = "Stack", module = "rpds", frozen, sequence)]
struct StackPy {
    inner: StackSync<Py<PyAny>>,
}

impl From<StackSync<Py<PyAny>>> for StackPy {
    fn from(elements: StackSync<Py<PyAny>>) -> Self {
        StackPy { inner: elements }
    }
}

#[pymethods]
impl StackPy {
    #[new]
    #[pyo3(signature = (*args))]
    fn init(args: &Bound<'_, PyTuple>) -> PyResult<Self> {
        let mut inner = Stack::new_sync();
        if args.len() == 1 {
            for each in args.get_item(0)?.try_iter()? {
                inner.push_mut(each?.extract()?);
            }
        } else {
            for each in args {
                inner.push_mut(each.extract()?);
            }
        }
        Ok(StackPy { inner })
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<u64> {
        let mut hasher = DefaultHasher::new();

        self.inner
            .iter()
            .enumerate()
            .try_for_each(|(index, each)| {
                each.bind(py)
                    .hash()
                    .map_err(|_| {
                        PyTypeError::new_err(format!(
                            "Unhashable type at {} element in Stack: {}",
                            index,
                            each.bind(py)
                                .repr()
                                .and_then(|r| r.extract())
                                .unwrap_or("<repr> error".to_string())
                        ))
                    })
                    .map(|x| hasher.write_isize(x))
            })?;

        Ok(hasher.finish())
    }

    fn __iter__(slf: PyRef<'_, Self>) -> StackIterator {
        StackIterator {
            inner: slf.inner.clone(),
        }
    }

    fn __len__(&self) -> usize {
        self.inner.size()
    }

    fn __richcmp__(&self, other: &Self, op: CompareOp, py: Python<'_>) -> PyResult<Py<PyAny>> {
        richcmp_eq(op, py, || {
            if std::ptr::eq(self, other) {
                return Ok(true);
            }
            seq_eq(
                self.inner.size(),
                other.inner.size(),
                self.inner.iter(),
                other.inner.iter(),
                py,
            )
        })
    }

    fn __repr__(&self, py: Python) -> PyResult<String> {
        let contents = self.inner.into_iter().map(|k| {
            Ok(k.into_pyobject(py)?
                .call_method0("__repr__")
                .and_then(|r| r.extract())
                .unwrap_or("<repr failed>".to_owned()))
        });
        let mut contents = contents.collect::<Result<Vec<_>, PyErr>>()?;
        contents.reverse();
        Ok(format!("Stack([{}])", contents.join(", ")))
    }

    fn peek(&self, py: Python) -> PyResult<Py<PyAny>> {
        if let Some(peeked) = self.inner.peek() {
            Ok(peeked.clone_ref(py))
        } else {
            Err(PyIndexError::new_err("peeked an empty stack"))
        }
    }

    fn pop(&self) -> PyResult<StackPy> {
        if let Some(popped) = self.inner.pop() {
            Ok(StackPy { inner: popped })
        } else {
            Err(PyIndexError::new_err("popped an empty stack"))
        }
    }

    fn push(&self, other: Py<PyAny>) -> StackPy {
        StackPy {
            inner: self.inner.push(other),
        }
    }
}

#[pyclass(module = "rpds")]
struct StackIterator {
    inner: StackSync<Py<PyAny>>,
}

#[pymethods]
impl StackIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(mut slf: PyRefMut<'_, Self>) -> Option<Py<PyAny>> {
        let first_op = slf.inner.peek()?;
        let first = first_op.clone_ref(slf.py());

        slf.inner = slf.inner.pop()?;

        Some(first)
    }
}

#[pyclass(module = "rpds")]
struct QueueIterator {
    inner: QueueSync<Py<PyAny>>,
}

#[pymethods]
impl QueueIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(mut slf: PyRefMut<'_, Self>) -> Option<Py<PyAny>> {
        let first_op = slf.inner.peek()?;
        let first = first_op.clone_ref(slf.py());
        slf.inner = slf.inner.dequeue()?;
        Some(first)
    }
}

#[repr(transparent)]
#[pyclass(name = "Queue", module = "rpds", frozen, sequence)]
struct QueuePy {
    inner: QueueSync<Py<PyAny>>,
}

impl From<QueueSync<Py<PyAny>>> for QueuePy {
    fn from(elements: QueueSync<Py<PyAny>>) -> Self {
        QueuePy { inner: elements }
    }
}

impl<'py> FromPyObject<'_, 'py> for QueuePy {
    type Error = PyErr;

    fn extract(ob: Borrowed<'_, 'py, PyAny>) -> Result<Self, Self::Error> {
        if let Ok(queue) = ob.cast::<QueuePy>() {
            return Ok(QueuePy {
                inner: queue.get().inner.clone(),
            });
        }
        let mut ret = Queue::new_sync();
        for each in ob.try_iter()? {
            ret.enqueue_mut(each?.extract()?);
        }
        Ok(QueuePy { inner: ret })
    }
}

#[pymethods]
impl QueuePy {
    #[new]
    #[pyo3(signature = (*elements))]
    fn init(elements: &Bound<'_, PyTuple>, py: Python<'_>) -> PyResult<Self> {
        let mut ret: QueuePy;
        if elements.len() == 1 {
            ret = elements.get_item(0)?.extract()?;
        } else {
            ret = QueuePy {
                inner: Queue::new_sync(),
            };
            if elements.len() > 1 {
                for each in elements {
                    ret.inner.enqueue_mut(each.into_pyobject(py)?.unbind());
                }
            }
        }
        Ok(ret)
    }

    fn __richcmp__(&self, other: &Self, op: CompareOp, py: Python<'_>) -> PyResult<Py<PyAny>> {
        richcmp_eq(op, py, || {
            if std::ptr::eq(self, other) {
                return Ok(true);
            }
            seq_eq(
                self.inner.len(),
                other.inner.len(),
                self.inner.iter(),
                other.inner.iter(),
                py,
            )
        })
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<u64> {
        let mut hasher = DefaultHasher::new();

        self.inner
            .iter()
            .enumerate()
            .try_for_each(|(index, each)| {
                each.bind(py)
                    .hash()
                    .map_err(|_| {
                        PyTypeError::new_err(format!(
                            "Unhashable type at {} element in Queue: {}",
                            index,
                            each.bind(py)
                                .repr()
                                .and_then(|r| r.extract())
                                .unwrap_or("<repr> error".to_string())
                        ))
                    })
                    .map(|x| hasher.write_isize(x))
            })?;

        Ok(hasher.finish())
    }

    fn __iter__(slf: PyRef<'_, Self>) -> QueueIterator {
        QueueIterator {
            inner: slf.inner.clone(),
        }
    }

    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn __repr__(&self, py: Python) -> PyResult<String> {
        let contents = self.inner.into_iter().map(|k| {
            Ok(k.into_pyobject(py)?
                .call_method0("__repr__")
                .and_then(|r| r.extract())
                .unwrap_or("<repr failed>".to_owned()))
        });
        let contents = contents.collect::<Result<Vec<_>, PyErr>>()?;
        Ok(format!("Queue([{}])", contents.join(", ")))
    }

    fn peek(&self, py: Python) -> PyResult<Py<PyAny>> {
        if let Some(peeked) = self.inner.peek() {
            Ok(peeked.clone_ref(py))
        } else {
            Err(PyIndexError::new_err("peeked an empty queue"))
        }
    }

    fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    fn enqueue(&self, value: Bound<'_, PyAny>) -> Self {
        QueuePy {
            inner: self.inner.enqueue(value.into()),
        }
    }

    fn dequeue(&self) -> PyResult<QueuePy> {
        if let Some(inner) = self.inner.dequeue() {
            Ok(QueuePy { inner })
        } else {
            Err(PyIndexError::new_err("dequeued an empty queue"))
        }
    }
}

#[pyclass(module = "rpds")]
struct VectorIterator {
    inner: VectorSync<Py<PyAny>>,
    index: usize,
}

#[pymethods]
impl VectorIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(mut slf: PyRefMut<'_, Self>) -> Option<Py<PyAny>> {
        let next = slf.inner.get(slf.index)?.clone_ref(slf.py());
        slf.index += 1;
        Some(next)
    }
}

#[repr(transparent)]
#[pyclass(name = "Vector", module = "rpds", frozen, sequence)]
struct VectorPy {
    inner: VectorSync<Py<PyAny>>,
}

impl<'py> FromPyObject<'_, 'py> for VectorPy {
    type Error = PyErr;

    fn extract(ob: Borrowed<'_, 'py, PyAny>) -> Result<Self, Self::Error> {
        if let Ok(vector) = ob.cast::<VectorPy>() {
            return Ok(VectorPy {
                inner: vector.get().inner.clone(),
            });
        }
        let mut ret = Vector::new_sync();
        for each in ob.try_iter()? {
            ret.push_back_mut(each?.unbind());
        }
        Ok(VectorPy { inner: ret })
    }
}

impl VectorPy {
    /// Resolve a possibly negative Python index to a position in the vector.
    fn position(&self, index: &Bound<'_, PyAny>) -> PyResult<usize> {
        let py = index.py();
        // Unlike extracting an isize, this raises IndexError (not
        // OverflowError) for integers which are too large.
        let mut position = unsafe {
            pyo3::ffi::PyNumber_AsSsize_t(index.as_ptr(), PyIndexError::type_object_raw(py).cast())
        };
        if position == -1 {
            if let Some(err) = PyErr::take(py) {
                return Err(err);
            }
        }
        if position < 0 {
            position += self.inner.len() as isize;
        }
        usize::try_from(position)
            .ok()
            .filter(|&position| position < self.inner.len())
            .ok_or_else(|| PyIndexError::new_err("vector index out of range"))
    }
}

#[pymethods]
impl VectorPy {
    #[new]
    #[pyo3(signature = (*elements))]
    fn init(elements: &Bound<'_, PyTuple>) -> PyResult<Self> {
        if elements.len() == 1 {
            elements.get_item(0)?.extract()
        } else {
            elements.as_any().extract()
        }
    }

    fn __len__(&self) -> usize {
        self.inner.len()
    }

    /// Return the element at an index, or a new Vector for a slice.
    ///
    /// Slicing copies the selected elements, it does not share structure with
    /// the original vector.
    fn __getitem__(&self, index: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let py = index.py();
        let Ok(slice) = index.cast::<PySlice>() else {
            return Ok(self.inner[self.position(index)?].clone_ref(py));
        };
        let indices = slice.indices(self.inner.len() as isize)?;
        let mut inner = Vector::new_sync();
        for n in 0..indices.slicelength as isize {
            let position = (indices.start + n * indices.step) as usize;
            inner.push_back_mut(self.inner[position].clone_ref(py));
        }
        Ok(Py::new(py, VectorPy { inner })?.into_any())
    }

    fn __contains__(&self, value: &Bound<'_, PyAny>) -> PyResult<bool> {
        for each in self.inner.iter() {
            if py_eq_bound(each, value, value.py())? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn __repr__(&self, py: Python) -> String {
        let contents = self.inner.iter().map(|each| {
            each.bind(py)
                .repr()
                .and_then(|r| r.extract())
                .unwrap_or("<repr failed>".to_owned())
        });
        format!("Vector([{}])", contents.collect::<Vec<_>>().join(", "))
    }

    fn __richcmp__(&self, other: &Self, op: CompareOp, py: Python<'_>) -> PyResult<Py<PyAny>> {
        richcmp_eq(op, py, || {
            if std::ptr::eq(self, other) {
                return Ok(true);
            }
            seq_eq(
                self.inner.len(),
                other.inner.len(),
                self.inner.iter(),
                other.inner.iter(),
                py,
            )
        })
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<u64> {
        let mut hasher = DefaultHasher::new();

        self.inner
            .iter()
            .enumerate()
            .try_for_each(|(index, each)| {
                each.bind(py)
                    .hash()
                    .map_err(|_| {
                        PyTypeError::new_err(format!(
                            "Unhashable type at {} element in Vector: {}",
                            index,
                            each.bind(py)
                                .repr()
                                .and_then(|r| r.extract())
                                .unwrap_or("<repr> error".to_string())
                        ))
                    })
                    .map(|x| hasher.write_isize(x))
            })?;

        Ok(hasher.finish())
    }

    fn __iter__(slf: PyRef<'_, Self>) -> VectorIterator {
        VectorIterator {
            inner: slf.inner.clone(),
            index: 0,
        }
    }

    fn __reduce__(slf: PyRef<'_, Self>) -> (Bound<'_, PyType>, (Vec<Py<PyAny>>,)) {
        (
            VectorPy::type_object(slf.py()),
            (slf.inner.iter().map(|e| e.clone_ref(slf.py())).collect(),),
        )
    }

    #[getter]
    fn first(&self) -> PyResult<&Py<PyAny>> {
        self.inner
            .first()
            .ok_or_else(|| PyIndexError::new_err("empty vector has no first element"))
    }

    #[getter]
    fn last(&self) -> PyResult<&Py<PyAny>> {
        self.inner
            .last()
            .ok_or_else(|| PyIndexError::new_err("empty vector has no last element"))
    }

    fn set(&self, index: &Bound<'_, PyAny>, value: Py<PyAny>) -> PyResult<VectorPy> {
        let mut inner = self.inner.clone();
        inner.set_mut(self.position(index)?, value);
        Ok(VectorPy { inner })
    }

    fn push_back(&self, value: Py<PyAny>) -> VectorPy {
        VectorPy {
            inner: self.inner.push_back(value),
        }
    }

    fn drop_last(&self) -> PyResult<VectorPy> {
        if let Some(inner) = self.inner.drop_last() {
            Ok(VectorPy { inner })
        } else {
            Err(PyIndexError::new_err("empty vector has no last element"))
        }
    }

    #[pyo3(signature = (value, start=None, stop=None))]
    fn index(
        &self,
        value: &Bound<'_, PyAny>,
        start: Option<&Bound<'_, PyAny>>,
        stop: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<usize> {
        let py = value.py();
        // Bounds here clamp exactly as they do when slicing.
        let bounds = PySlice::type_object(py)
            .call1((start, stop))?
            .cast_into::<PySlice>()?
            .indices(self.inner.len() as isize)?;
        for index in bounds.start..bounds.stop {
            if py_eq_bound(&self.inner[index as usize], value, py)? {
                return Ok(index as usize);
            }
        }
        Err(PyValueError::new_err("value is not in vector"))
    }

    fn count(&self, value: &Bound<'_, PyAny>) -> PyResult<usize> {
        let mut count = 0;
        for each in self.inner.iter() {
            if py_eq_bound(each, value, value.py())? {
                count += 1;
            }
        }
        Ok(count)
    }
}

#[pymodule]
#[pyo3(name = "rpds")]
fn rpds_py(py: Python, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<HashTrieMapPy>()?;
    m.add_class::<HashTrieSetPy>()?;
    m.add_class::<ListPy>()?;
    m.add_class::<StackPy>()?;
    m.add_class::<QueuePy>()?;
    m.add_class::<VectorPy>()?;

    PyMapping::register::<HashTrieMapPy>(py)?;

    let abc = PyModule::import(py, "collections.abc")?;

    abc.getattr("Set")?
        .call_method1("register", (HashTrieSetPy::type_object(py),))?;

    abc.getattr("MappingView")?
        .call_method1("register", (KeysView::type_object(py),))?;
    abc.getattr("MappingView")?
        .call_method1("register", (ValuesView::type_object(py),))?;
    abc.getattr("MappingView")?
        .call_method1("register", (ItemsView::type_object(py),))?;

    abc.getattr("KeysView")?
        .call_method1("register", (KeysView::type_object(py),))?;
    abc.getattr("ValuesView")?
        .call_method1("register", (ValuesView::type_object(py),))?;
    abc.getattr("ItemsView")?
        .call_method1("register", (ItemsView::type_object(py),))?;

    abc.getattr("Sequence")?
        .call_method1("register", (VectorPy::type_object(py),))?;

    Ok(())
}
