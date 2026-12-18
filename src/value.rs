// Copyright (c) 2015-2021 Georg Brandl.  Licensed under the Apache License,
// Version 2.0 <LICENSE-APACHE or http://www.apache.org/licenses/LICENSE-2.0>
// or the MIT license <LICENSE-MIT or http://opensource.org/licenses/MIT>, at
// your option. This file may not be copied, modified, or distributed except
// according to those terms.

//! Python values, and serialization instances for them.

use hashbrown::HashTable;
use num_bigint::BigInt;
use num_bigint::Sign;
use num_traits::Float;
use num_traits::Signed;
use num_traits::FromPrimitive;
use num_traits::ToPrimitive;
use std::cell::Ref;
use std::cell::RefCell;
use std::cell::RefMut;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::btree_set;
use std::fmt;
use std::hash::BuildHasher;
use std::hash::Hash;
use std::hash::Hasher;
use hashbrown::DefaultHashBuilder;
use std::mem;
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::slice;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering as AtomicOrdering;

pub use crate::value_impls::from_value;
pub use crate::value_impls::to_value;

use self::sealed::Garbage;
use self::sealed::Payload;
use crate::error::Error;
use crate::error::ErrorCode;
use crate::object::DictObject;
use crate::object::PickleObject;

static NEXT_SHARED_ID: AtomicU64 = AtomicU64::new(0);

fn next_id() -> u64 {
    NEXT_SHARED_ID.fetch_add(1, AtomicOrdering::Relaxed)
}

mod sealed {
    use std::collections::btree_set;
    use std::vec;

    use crate::value::HashableValue;
    use crate::value::Value;

    /// Lets the drop of `Shared`/`SharedFrozen` free nested values with a loop.
    pub trait Payload {
        /// Payloads that cannot hold values skip the drop walk.
        const NESTS: bool = true;

        /// Move the nested values out onto `garbage`.
        fn take_children(&mut self, garbage: &mut Vec<Garbage>);
    }

    /// Values moved out of dropped payloads, not yet dropped themselves.
    pub enum Garbage {
        Values(vec::IntoIter<Value>),
        Hashables(vec::IntoIter<HashableValue>),
        Set(btree_set::IntoIter<HashableValue>),
        Entries(vec::IntoIter<(HashableValue, Value)>),
    }
}

/// A payload type that [`Shared`] and [`SharedFrozen`] can hold.
///
/// Sealed. It is implemented for the payloads of [`Value`] and
/// [`HashableValue`]: `Vec<u8>`, `String`, `Vec<Value>`, `Vec<HashableValue>`,
/// `BTreeSet<HashableValue>`, [`Dict`] and `Box<dyn PickleObject>`. Dropping
/// the last reference to a payload frees the values nested in it with a loop
/// instead of recursion, so values of any depth drop without overflowing the
/// stack.
pub trait SharedPayload: Payload {}

impl Payload for Vec<u8> {
    const NESTS: bool = false;

    fn take_children(&mut self, _garbage: &mut Vec<Garbage>) {}
}

impl SharedPayload for Vec<u8> {}

impl Payload for String {
    const NESTS: bool = false;

    fn take_children(&mut self, _garbage: &mut Vec<Garbage>) {}
}

impl SharedPayload for String {}

impl Payload for Vec<Value> {
    fn take_children(&mut self, garbage: &mut Vec<Garbage>) {
        if !self.is_empty() {
            garbage.push(Garbage::Values(mem::take(self).into_iter()));
        }
    }
}

impl SharedPayload for Vec<Value> {}

impl Payload for Vec<HashableValue> {
    fn take_children(&mut self, garbage: &mut Vec<Garbage>) {
        if !self.is_empty() {
            garbage.push(Garbage::Hashables(mem::take(self).into_iter()));
        }
    }
}

impl SharedPayload for Vec<HashableValue> {}

impl Payload for BTreeSet<HashableValue> {
    fn take_children(&mut self, garbage: &mut Vec<Garbage>) {
        if !self.is_empty() {
            garbage.push(Garbage::Set(mem::take(self).into_iter()));
        }
    }
}

impl SharedPayload for BTreeSet<HashableValue> {}

impl Payload for Dict {
    fn take_children(&mut self, garbage: &mut Vec<Garbage>) {
        let entries = self.take_entries();
        if !entries.is_empty() {
            garbage.push(Garbage::Entries(entries.into_iter()));
        }
    }
}

impl SharedPayload for Dict {}

impl Payload for Box<dyn PickleObject> {
    fn take_children(&mut self, garbage: &mut Vec<Garbage>) {
        // Custom objects drop their own state.
        let Some(object) = self
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<DictObject>())
        else {
            return;
        };

        object.state_mut().take_children(garbage);
    }
}

impl SharedPayload for Box<dyn PickleObject> {}

pub struct Shared<T>(ManuallyDrop<Rc<RefCell<T>>>, u64)
where
    T: SharedPayload;

impl<T> Clone for Shared<T>
where
    T: SharedPayload,
{
    fn clone(&self) -> Self {
        Shared::from_rc(Rc::clone(&self.0), self.1)
    }
}

impl<T> Drop for Shared<T>
where
    T: SharedPayload,
{
    fn drop(&mut self) {
        // SAFETY: `drop` runs once and nothing reads `self.0` afterwards.
        let rc = unsafe { ManuallyDrop::take(&mut self.0) };
        if !T::NESTS {
            return;
        }

        // `into_inner` frees the value before its children drop, so a `Weak`
        // can no longer reach the emptied container while they do.
        let Some(cell) = Rc::into_inner(rc) else {
            return;
        };
        let mut garbage = Vec::new();
        cell.into_inner().take_children(&mut garbage);
        free(garbage);
    }
}

impl<T> Shared<T>
where
    T: SharedPayload,
{
    pub fn new(value: T) -> Self {
        Shared::from_rc(Rc::new(RefCell::new(value)), next_id())
    }

    pub fn inner<'a>(&'a self) -> Ref<'a, T> {
        self.0.borrow()
    }

    pub fn inner_mut<'a>(&'a self) -> RefMut<'a, T> {
        self.0.borrow_mut()
    }

    /// Returns true if two `Shared` values point to the same allocation.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn stable_id(&self) -> u64 {
        self.1
    }

    /// Returns the raw pointer to the inner `RefCell<T>` for identity comparison.
    pub fn rc_ptr(&self) -> *const T {
        self.0.as_ptr()
    }

    /// Identity of the allocation, matching [`WeakValue::as_ptr`].
    pub(crate) fn addr(&self) -> *const () {
        Rc::as_ptr(&self.0) as *const ()
    }

    /// Whether the payload is mutably borrowed, so `inner` would panic.
    pub(crate) fn is_borrowed_mut(&self) -> bool {
        self.0.try_borrow().is_err()
    }

    /// Downgrade to a non-owning `Weak` handle (used to break reference cycles).
    pub fn downgrade(&self) -> std::rc::Weak<RefCell<T>> {
        Rc::downgrade(&self.0)
    }

    /// Rebuild a `Shared` from a strong `Rc` and a stable id.
    pub(crate) fn from_rc(rc: Rc<RefCell<T>>, id: u64) -> Self {
        Shared(ManuallyDrop::new(rc), id)
    }

    fn into_rc(self) -> Rc<RefCell<T>> {
        let mut this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again, so the `Rc` is
        // taken exactly once.
        unsafe { ManuallyDrop::take(&mut this.0) }
    }

    /// Move the payload's nested values to `garbage` if this is the last
    /// strong reference, after freeing the payload's allocation.
    fn dismantle(self, garbage: &mut Vec<Garbage>) {
        if let Some(cell) = Rc::into_inner(self.into_rc()) {
            cell.into_inner().take_children(garbage);
        }
    }
}

impl<T> fmt::Debug for Shared<T>
where
    T: SharedPayload + fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Shared(")?;
        self.0.fmt(f)?;
        write!(f, ")")
    }
}

impl<T> From<T> for Shared<T>
where
    T: SharedPayload,
{
    fn from(value: T) -> Self {
        Shared::new(value)
    }
}

impl<T> From<SharedFrozen<T>> for Shared<T>
where
    T: SharedPayload + Clone + Default,
{
    fn from(value: SharedFrozen<T>) -> Self {
        Shared::new(value.into_raw_or_cloned())
    }
}

impl<T> Shared<T>
where
    T: SharedPayload + Clone + Default,
{
    /// Take the payload if this is the last strong reference, else clone it.
    pub fn into_raw_or_cloned(self) -> T {
        match Rc::try_unwrap(self.into_rc()) {
            Ok(cell) => cell.into_inner(),
            Err(rc) => rc.borrow().clone(),
        }
    }
}

impl<T> std::cmp::PartialEq for Shared<T>
where
    T: SharedPayload + std::cmp::PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        if Rc::ptr_eq(&self.0, &other.0) {
            return true;
        }

        let this_inner = self.0.borrow();
        let other_inner = other.0.borrow();

        this_inner.eq(&other_inner)
    }
}

impl<T> Eq for Shared<T> where T: SharedPayload + Eq {}

impl<T> PartialOrd for Shared<T>
where
    T: SharedPayload + PartialOrd,
{
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.0.borrow().partial_cmp(&*other.0.borrow())
    }
}

impl<T> Ord for Shared<T>
where
    T: SharedPayload + Ord,
{
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.borrow().cmp(&*other.0.borrow())
    }
}

pub struct SharedFrozen<T>(ManuallyDrop<Rc<T>>)
where
    T: SharedPayload;

impl<T> Clone for SharedFrozen<T>
where
    T: SharedPayload,
{
    fn clone(&self) -> Self {
        SharedFrozen(ManuallyDrop::new(Rc::clone(&self.0)))
    }
}

impl<T> Drop for SharedFrozen<T>
where
    T: SharedPayload,
{
    fn drop(&mut self) {
        // SAFETY: `drop` runs once and nothing reads `self.0` afterwards.
        let rc = unsafe { ManuallyDrop::take(&mut self.0) };
        if !T::NESTS {
            return;
        }

        // Succeeds for the last strong reference whatever `Weak`s exist, so
        // those cannot force a recursive drop.
        let Some(mut payload) = Rc::into_inner(rc) else {
            return;
        };
        let mut garbage = Vec::new();
        payload.take_children(&mut garbage);
        free(garbage);
    }
}

impl<T> SharedFrozen<T>
where
    T: SharedPayload,
{
    pub fn new(value: T) -> Self {
        SharedFrozen(ManuallyDrop::new(Rc::new(value)))
    }

    pub fn inner(&self) -> &T {
        self.0.as_ref()
    }

    /// Returns true if two `SharedFrozen` values point to the same allocation.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Returns a reference to the inner `Rc<T>`.
    pub fn rc_ref(&self) -> &Rc<T> {
        &self.0
    }

    /// Identity of the allocation.
    pub(crate) fn addr(&self) -> *const () {
        Rc::as_ptr(&self.0) as *const ()
    }

    fn into_rc(self) -> Rc<T> {
        let mut this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again, so the `Rc` is
        // taken exactly once.
        unsafe { ManuallyDrop::take(&mut this.0) }
    }

    /// Move the payload's nested values to `garbage` if this is the last
    /// strong reference, after freeing the payload's allocation.
    fn dismantle(self, garbage: &mut Vec<Garbage>) {
        if let Some(mut payload) = Rc::into_inner(self.into_rc()) {
            payload.take_children(garbage);
        }
    }
}

impl<T> fmt::Debug for SharedFrozen<T>
where
    T: SharedPayload + fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SharedFrozen(")?;
        self.0.fmt(f)?;
        write!(f, ")")
    }
}

impl<T> From<T> for SharedFrozen<T>
where
    T: SharedPayload,
{
    fn from(value: T) -> Self {
        SharedFrozen::new(value)
    }
}

impl<T> From<Shared<T>> for SharedFrozen<T>
where
    T: SharedPayload + Clone + Default,
{
    fn from(value: Shared<T>) -> Self {
        SharedFrozen::new(value.into_raw_or_cloned())
    }
}

impl<T> SharedFrozen<T>
where
    T: SharedPayload + Clone + Default,
{
    /// Take the payload if this is the last strong reference, else clone it.
    pub fn into_raw_or_cloned(self) -> T {
        match Rc::try_unwrap(self.into_rc()) {
            Ok(payload) => payload,
            Err(rc) => T::clone(&rc),
        }
    }
}

impl<T> std::cmp::PartialEq for SharedFrozen<T>
where
    T: SharedPayload + std::cmp::PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        if Rc::ptr_eq(&self.0, &other.0) {
            return true;
        }

        let this_inner = self.inner();
        let other_inner = other.inner();

        this_inner.eq(other_inner)
    }
}

impl<T> Eq for SharedFrozen<T> where T: SharedPayload + Eq {}

impl<T> PartialOrd for SharedFrozen<T>
where
    T: SharedPayload + PartialOrd,
{
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.inner().partial_cmp(other.inner())
    }
}

impl<T> Ord for SharedFrozen<T>
where
    T: SharedPayload + Ord,
{
    fn cmp(&self, other: &Self) -> Ordering {
        self.inner().cmp(other.inner())
    }
}

/// A Python dictionary: `(key, value)` entries in insertion order, like a
/// Python 3.7+ `dict` and the order a pickle writes them in.
///
/// Keys are unique under `HashableValue`'s `PartialEq`, which treats equal
/// numbers of different types as one key, as Python does. Inserting an
/// existing key keeps its first key and position and replaces the value.
/// Since NaN != NaN, a NaN key is never found by lookup; Python finds one
/// only by identity.
///
/// Pickle dicts and object-state maps are overwhelmingly small, so a dict of
/// up to 64 entries is just its entry `Vec`, searched linearly. A longer dict
/// also gets a hash index with a per-dict random seed.
#[derive(Clone)]
pub struct Dict {
    repr: Repr,
}

type Entry = (HashableValue, Value);

impl Dict {
    /// Dicts longer than this get a hash index. Shorter ones are searched
    /// linearly: the index would cost a large share of their memory.
    const INDEX_FROM: usize = 64;

    /// Batches up to this size are deduplicated by linear search.
    const SCAN_BATCH: usize = 8;

    pub fn new() -> Self {
        Self {
            repr: Repr::Small(Vec::new()),
        }
    }

    pub fn len(&self) -> usize {
        self.entries().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries().is_empty()
    }

    pub fn get(&self, key: &HashableValue) -> Option<&Value> {
        self.position(key).map(|idx| &self.entries()[idx].1)
    }

    pub fn get_mut(&mut self, key: &HashableValue) -> Option<&mut Value> {
        let idx = self.position(key)?;

        Some(&mut self.entries_mut()[idx].1)
    }

    pub fn contains_key(&self, key: &HashableValue) -> bool {
        self.position(key).is_some()
    }

    /// Insert a key/value pair. An existing key keeps its key and position
    /// and gets the new value; the previous value is returned.
    pub fn insert(&mut self, key: HashableValue, value: Value) -> Option<Value> {
        if let Some(idx) = self.position(&key) {
            return Some(mem::replace(&mut self.entries_mut()[idx].1, value));
        }

        match &mut self.repr {
            Repr::Small(entries) => {
                entries.push((key, value));
                if entries.len() > Self::INDEX_FROM {
                    let entries = mem::take(entries);
                    self.repr = Repr::Indexed(Box::new(Indexed::new(entries)));
                }
            }
            Repr::Indexed(indexed) => indexed.push(key, value),
        }

        None
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&HashableValue, &Value)> {
        self.entries().iter().map(|(k, v)| (k, v))
    }

    pub fn keys(&self) -> impl ExactSizeIterator<Item = &HashableValue> {
        self.entries().iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl ExactSizeIterator<Item = &Value> {
        self.entries().iter().map(|(_, v)| v)
    }

    pub fn values_mut(&mut self) -> impl ExactSizeIterator<Item = &mut Value> {
        self.entries_mut().iter_mut().map(|(_, v)| v)
    }

    /// Values from position `start` on. Unlike `values_mut().skip(start)`,
    /// this does not step through the skipped entries.
    pub(crate) fn values_mut_from(&mut self, start: usize) -> impl Iterator<Item = &mut Value> {
        let entries = self.entries_mut();
        let start = start.min(entries.len());
        entries[start..].iter_mut().map(|(_, v)| v)
    }

    /// The entries in dict order.
    pub fn as_slice(&self) -> &[(HashableValue, Value)] {
        self.entries()
    }

    pub fn into_entries(self) -> Vec<(HashableValue, Value)> {
        self.repr.into_entries()
    }

    fn entries(&self) -> &[Entry] {
        match &self.repr {
            Repr::Small(entries) => entries,
            Repr::Indexed(indexed) => &indexed.entries,
        }
    }

    /// Mutable entries; their keys must not change, or the index goes stale.
    fn entries_mut(&mut self) -> &mut [Entry] {
        match &mut self.repr {
            Repr::Small(entries) => entries,
            Repr::Indexed(indexed) => &mut indexed.entries,
        }
    }

    /// Make room for `additional` more entries. A first batch gets exactly
    /// its size, since most dicts are filled by one batch and never grow.
    fn reserve(&mut self, additional: usize) {
        match &mut self.repr {
            Repr::Small(entries) if entries.capacity() == 0 => entries.reserve_exact(additional),
            Repr::Small(entries) => entries.reserve(additional),
            Repr::Indexed(indexed) => {
                let Indexed {
                    entries,
                    positions,
                    hasher,
                } = &mut **indexed;
                entries.reserve(additional);
                positions.reserve(additional, |&slot| hasher.hash_one(&entries[slot as usize].0));
            }
        }
    }

    /// Drop spare capacity left by batched inserts.
    pub(crate) fn shrink_to_fit(&mut self) {
        match &mut self.repr {
            Repr::Small(entries) => entries.shrink_to_fit(),
            Repr::Indexed(indexed) => {
                let Indexed {
                    entries,
                    positions,
                    hasher,
                } = &mut **indexed;
                entries.shrink_to_fit();
                positions.shrink_to_fit(|&slot| hasher.hash_one(&entries[slot as usize].0));
            }
        }
    }

    /// Insert a batch into an unindexed dict that stays at most `INDEX_FROM`
    /// long, finding repeated keys with a scratch table shared by all dicts
    /// on the thread. Returns the batch untouched when the scratch table is
    /// in use.
    fn extend_small(&mut self, batch: Vec<Entry>) -> Option<Vec<Entry>> {
        thread_local! {
            static SCRATCH: RefCell<(HashTable<u32>, DefaultHashBuilder)> =
                RefCell::new((HashTable::new(), DefaultHashBuilder::default()));
        }

        let Repr::Small(entries) = &mut self.repr else {
            return Some(batch);
        };
        SCRATCH.with(|scratch| {
            let Ok(mut scratch) = scratch.try_borrow_mut() else {
                return Some(batch);
            };
            let (positions, hasher) = &mut *scratch;
            positions.clear();
            for (idx, (key, _)) in entries.iter().enumerate() {
                let hash = hasher.hash_one(key);
                positions.insert_unique(hash, position_slot(idx), |&slot| {
                    hasher.hash_one(&entries[slot as usize].0)
                });
            }
            for (key, value) in batch {
                let hash = hasher.hash_one(&key);
                match positions.find(hash, |&slot| entries[slot as usize].0 == key) {
                    Some(&slot) => entries[slot as usize].1 = value,
                    None => {
                        let slot = position_slot(entries.len());
                        entries.push((key, value));
                        positions.insert_unique(hash, slot, |&slot| {
                            hasher.hash_one(&entries[slot as usize].0)
                        });
                    }
                }
            }
            None
        })
    }

    fn take_entries(&mut self) -> Vec<Entry> {
        mem::take(&mut self.repr).into_entries()
    }

    fn position(&self, key: &HashableValue) -> Option<usize> {
        match &self.repr {
            Repr::Small(entries) => entries.iter().position(|(k, _)| k == key),
            Repr::Indexed(indexed) => indexed.position(key),
        }
    }
}

impl FromIterator<(HashableValue, Value)> for Dict {
    fn from_iter<I: IntoIterator<Item = (HashableValue, Value)>>(iter: I) -> Self {
        let mut dict = Dict::new();
        dict.extend(iter);

        dict
    }
}

impl IntoIterator for Dict {
    type Item = (HashableValue, Value);
    type IntoIter = std::vec::IntoIter<(HashableValue, Value)>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_entries().into_iter()
    }
}

impl<'a> IntoIterator for &'a Dict {
    type Item = (&'a HashableValue, &'a Value);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (HashableValue, Value)>,
        fn(&'a (HashableValue, Value)) -> (&'a HashableValue, &'a Value),
    >;
    fn into_iter(self) -> Self::IntoIter {
        self.entries().iter().map(|(k, v)| (k, v))
    }
}

impl Default for Dict {
    fn default() -> Self {
        Self::new()
    }
}

/// Inserts in order: a repeated key keeps its first position and takes the
/// last value.
impl Extend<(HashableValue, Value)> for Dict {
    fn extend<I: IntoIterator<Item = (HashableValue, Value)>>(&mut self, iter: I) {
        let mut batch: Vec<Entry> = iter.into_iter().collect();
        self.reserve(batch.len());
        let fits_small =
            matches!(&self.repr, Repr::Small(entries) if entries.len() + batch.len() <= Self::INDEX_FROM);
        if fits_small && batch.len() > Self::SCAN_BATCH {
            match self.extend_small(batch) {
                None => return,
                Some(rest) => batch = rest,
            }
        }
        for (k, v) in batch {
            self.insert(k, v);
        }
    }
}

/// Equal when both hold the same keys with equal values, in any order, as
/// Python compares dicts.
impl PartialEq for Dict {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len()
            && self
                .iter()
                .all(|(key, value)| other.get(key).is_some_and(|other_value| value == other_value))
    }
}

impl fmt::Debug for Dict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

#[derive(Clone)]
enum Repr {
    // A `Box` keeps the large case out of line, so a dict stays one `Vec`
    // wide.
    Small(Vec<Entry>),
    Indexed(Box<Indexed>),
}

impl Default for Repr {
    fn default() -> Self {
        Repr::Small(Vec::new())
    }
}

impl Repr {
    fn into_entries(self) -> Vec<Entry> {
        match self {
            Repr::Small(entries) => entries,
            Repr::Indexed(indexed) => indexed.entries,
        }
    }
}

/// Entries with a hash index of their positions.
#[derive(Clone)]
struct Indexed {
    entries: Vec<Entry>,
    positions: HashTable<u32>,
    // Seeded per dict, so crafted keys cannot be chosen to collide.
    hasher: DefaultHashBuilder,
}

impl Indexed {
    fn new(entries: Vec<Entry>) -> Self {
        let hasher = DefaultHashBuilder::default();
        // Sized for the entries' capacity, which `reserve` set for the batch
        // being inserted.
        let mut positions = HashTable::with_capacity(entries.capacity());
        for (idx, (key, _)) in entries.iter().enumerate() {
            let hash = hasher.hash_one(key);
            positions.insert_unique(hash, position_slot(idx), |&slot| {
                hasher.hash_one(&entries[slot as usize].0)
            });
        }

        Self {
            entries,
            positions,
            hasher,
        }
    }

    fn position(&self, key: &HashableValue) -> Option<usize> {
        let hash = self.hasher.hash_one(key);
        self.positions
            .find(hash, |&slot| self.entries[slot as usize].0 == *key)
            .map(|&slot| slot as usize)
    }

    /// Append a key known to be absent.
    fn push(&mut self, key: HashableValue, value: Value) {
        let hash = self.hasher.hash_one(&key);
        let slot = position_slot(self.entries.len());
        self.entries.push((key, value));

        let Indexed {
            entries,
            positions,
            hasher,
        } = self;
        positions.insert_unique(hash, slot, |&slot| hasher.hash_one(&entries[slot as usize].0));
    }
}

fn position_slot(idx: usize) -> u32 {
    u32::try_from(idx).expect("a dict holds fewer than 2^32 entries")
}

/// Represents all primitive builtin Python values that can be restored by
/// unpickling.
///
/// Note on integers: the distinction between the two types (short and long) is
/// very fuzzy in Python, and they can be used interchangeably.  In Python 3,
/// all integers are long integers, so all are pickled as such.  While decoding,
/// we simply put all integers that fit into an i64, and use `BigInt` for the
/// rest.
#[non_exhaustive]
pub enum Value {
    /// None
    None,
    /// Boolean
    Bool(bool),
    /// Short integer
    I64(i64),
    /// Long integer (unbounded length)
    Int(Box<BigInt>),
    /// Float
    F64(f64),
    /// Bytestring
    Bytes(SharedFrozen<Vec<u8>>),
    /// Unicode string
    String(SharedFrozen<String>),
    /// List
    List(Shared<Vec<Value>>),
    /// Tuple
    Tuple(SharedFrozen<Vec<Value>>),
    /// Set
    Set(Shared<BTreeSet<HashableValue>>),
    /// Frozen (immutable) set
    FrozenSet(SharedFrozen<BTreeSet<HashableValue>>),
    /// Dictionary (map), entries in insertion order (see [`Dict`]).
    Dict(Shared<Dict>),
    /// Python object reconstructed during unpickling
    Object(Shared<Box<dyn PickleObject>>),
    /// A non-owning back-edge into a container, produced only when unpickling a
    /// recursive structure (a cycle). Stored as a `Weak` reference so the cycle
    /// does not leak; `upgrade` recovers the target if still alive. Never
    /// appears in acyclic data.
    Weak(WeakValue),
}

/// The target of a [`Value::Weak`] back-edge. Only the mutable container kinds
/// (`List`, `Dict`, `Object`) can participate in a cycle; immutable values and
/// sets cannot reference themselves.
#[derive(Clone)]
#[non_exhaustive]
pub enum WeakValue {
    List(std::rc::Weak<RefCell<Vec<Value>>>, u64),
    Dict(std::rc::Weak<RefCell<Dict>>, u64),
    Object(std::rc::Weak<RefCell<Box<dyn PickleObject>>>, u64),
}

impl WeakValue {
    /// Recover the strong [`Value`] this back-edge points at, if still alive.
    pub fn upgrade(&self) -> Option<Value> {
        match self {
            WeakValue::List(w, id) => w.upgrade().map(|rc| Value::List(Shared::from_rc(rc, *id))),
            WeakValue::Dict(w, id) => w.upgrade().map(|rc| Value::Dict(Shared::from_rc(rc, *id))),
            WeakValue::Object(w, id) => w
                .upgrade()
                .map(|rc| Value::Object(Shared::from_rc(rc, *id))),
        }
    }

    /// Pointer identity of the target.
    pub fn as_ptr(&self) -> *const () {
        match self {
            WeakValue::List(w, _) => w.as_ptr() as *const (),
            WeakValue::Dict(w, _) => w.as_ptr() as *const (),
            WeakValue::Object(w, _) => w.as_ptr() as *const (),
        }
    }
}

impl fmt::Debug for WeakValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WeakValue(<cycle back-edge>)")
    }
}

/// Downgrade a `Value` container into the matching [`WeakValue`]; returns `None`
/// for non-container values (which cannot be cycle targets).
pub(crate) fn downgrade_value(v: &Value) -> Option<WeakValue> {
    match v {
        Value::List(s) => Some(WeakValue::List(s.downgrade(), s.stable_id())),
        Value::Dict(s) => Some(WeakValue::Dict(s.downgrade(), s.stable_id())),
        Value::Object(s) => Some(WeakValue::Object(s.downgrade(), s.stable_id())),
        _ => None,
    }
}

impl Clone for Value {
    fn clone(&self) -> Self {
        match self {
            Value::None => Value::None,
            Value::Bool(b) => Value::Bool(*b),
            Value::I64(i) => Value::I64(*i),
            Value::Int(i) => Value::Int(i.clone()),
            Value::F64(f) => Value::F64(*f),
            Value::Bytes(b) => Value::Bytes(b.clone()),
            Value::String(s) => Value::String(s.clone()),
            Value::List(l) => Value::List(l.clone()),
            Value::Tuple(t) => Value::Tuple(t.clone()),
            Value::Set(s) => Value::Set(s.clone()),
            Value::FrozenSet(s) => Value::FrozenSet(s.clone()),
            Value::Dict(d) => Value::Dict(d.clone()),
            Value::Object(o) => Value::Object(o.clone()),
            Value::Weak(w) => Value::Weak(w.clone()),
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        let mut stack = match shallow_eq(self, other) {
            Compare::Equal => return true,
            Compare::Unequal => return false,
            Compare::Descend(a, b) => vec![(a, b, 0)],
        };

        while let Some((a, b, idx)) = stack.last_mut() {
            // Dicts and object states pair entries by key, so their order
            // does not matter.
            let step = a.with_child(*idx, |key, a_value| {
                let b_value_eq = |b_value: &Value| shallow_eq(a_value, b_value);
                let step = match key {
                    Some(key) => b.with_value_for(key, b_value_eq),
                    None => b.with_child(*idx, |_, b_value| b_value_eq(b_value)),
                };

                step.unwrap_or(Compare::Unequal)
            });
            *idx += 1;
            match step {
                None => {
                    stack.pop();
                }
                Some(Compare::Equal) => {}
                Some(Compare::Unequal) => return false,
                Some(Compare::Descend(a, b)) => stack.push((a, b, 0)),
            }
        }

        true
    }
}

/// Result of comparing two values without looking inside containers.
enum Compare<T> {
    Equal,
    Unequal,
    // Same-kind containers of equal length, equal if their children are.
    Descend(T, T),
}

impl<T> From<bool> for Compare<T> {
    fn from(equal: bool) -> Self {
        if equal {
            Compare::Equal
        } else {
            Compare::Unequal
        }
    }
}

fn shallow_eq(a: &Value, b: &Value) -> Compare<Node> {
    let equal = match (a, b) {
        (Value::None, Value::None) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::I64(a), Value::I64(b)) => a == b,
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::I64(a), Value::Int(b)) => BigInt::from(*a) == **b,
        (Value::Int(a), Value::I64(b)) => **a == BigInt::from(*b),
        (Value::F64(a), Value::F64(b)) => a == b,
        (Value::Bytes(a), Value::Bytes(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Set(a), Value::Set(b)) => a == b,
        (Value::FrozenSet(a), Value::FrozenSet(b)) => a == b,
        (Value::List(a), Value::List(b)) => {
            if a.ptr_eq(b) {
                return Compare::Equal;
            }
            if a.inner().len() != b.inner().len() {
                return Compare::Unequal;
            }
            return Compare::Descend(Node::List(a.clone()), Node::List(b.clone()));
        }
        (Value::Tuple(a), Value::Tuple(b)) => {
            if a.ptr_eq(b) {
                return Compare::Equal;
            }
            if a.inner().len() != b.inner().len() {
                return Compare::Unequal;
            }
            return Compare::Descend(Node::Tuple(a.clone()), Node::Tuple(b.clone()));
        }
        (Value::Dict(a), Value::Dict(b)) => {
            if a.ptr_eq(b) {
                return Compare::Equal;
            }
            if a.inner().len() != b.inner().len() {
                return Compare::Unequal;
            }
            return Compare::Descend(Node::Dict(a.clone()), Node::Dict(b.clone()));
        }
        (Value::Object(a), Value::Object(b)) => {
            if a.ptr_eq(b) {
                return Compare::Equal;
            }

            let a_object = a.inner();
            let b_object = b.inner();
            let Some(a_dict) = dict_object(&**a_object) else {
                return a_object.eq_dyn(&**b_object).into();
            };
            let Some(b_dict) = dict_object(&**b_object) else {
                return Compare::Unequal;
            };
            if a_dict.class_info() != b_dict.class_info()
                || a_dict.state().len() != b_dict.state().len()
            {
                return Compare::Unequal;
            }

            return Compare::Descend(Node::Object(a.clone()), Node::Object(b.clone()));
        }
        // Back-edges are equal iff they point at the same container. Do not
        // follow/upgrade (a cycle would recurse forever).
        (Value::Weak(a), Value::Weak(b)) => a.as_ptr() == b.as_ptr(),
        _ => false,
    };

    equal.into()
}

variant_accessors!(Value {
    tuple Bool(bool) => bool;
    tuple I64(i64) => i64;
    tuple Int(Box<BigInt>) => int;
    tuple F64(f64) => f64;
    tuple Bytes(SharedFrozen<Vec<u8>>) => bytes;
    tuple String(SharedFrozen<String>) => string;
    tuple List(Shared<Vec<Value>>) => list;
    tuple Tuple(SharedFrozen<Vec<Value>>) => tuple;
    tuple Set(Shared<BTreeSet<HashableValue>>) => set;
    tuple FrozenSet(SharedFrozen<BTreeSet<HashableValue>>) => frozen_set;
    tuple Dict(Shared<Dict>) => dict;
    tuple Object(Shared<Box<dyn PickleObject>>) => object;
    tuple Weak(WeakValue) => weak;
    unit None => none;
});

/// Represents all primitive builtin Python values that can be contained
/// in a "hashable" context (i.e., as dictionary keys and set elements).
///
/// In Rust, the type is *not* hashable, since we use B-tree maps and sets
/// instead of the hash variants.  To be able to put all Value instances
/// into these B-trees, we implement a consistent ordering between all
/// the possible types (see below).
#[derive(Clone)]
#[non_exhaustive]
pub enum HashableValue {
    /// None
    None,
    /// Boolean
    Bool(bool),
    /// Short integer
    I64(i64),
    /// Long integer
    Int(Box<BigInt>),
    /// Float
    F64(f64),
    /// Bytestring
    Bytes(SharedFrozen<Vec<u8>>),
    /// Unicode string
    String(SharedFrozen<String>),
    /// Tuple
    Tuple(SharedFrozen<Vec<HashableValue>>),
    /// Frozen (immutable) set
    FrozenSet(SharedFrozen<BTreeSet<HashableValue>>),
}

variant_accessors!(HashableValue {
    tuple Bool(bool) => bool;
    tuple I64(i64) => i64;
    tuple Int(Box<BigInt>) => int;
    tuple F64(f64) => f64;
    tuple Bytes(SharedFrozen<Vec<u8>>) => bytes;
    tuple String(SharedFrozen<String>) => string;
    tuple Tuple(SharedFrozen<Vec<HashableValue>>) => tuple;
    tuple FrozenSet(SharedFrozen<BTreeSet<HashableValue>>) => frozen_set;
    unit None => none;
});

/// A container a traversal descends into. It holds its own reference, so a
/// stack of nodes does not borrow from the tree it walks.
#[derive(Clone)]
pub(crate) enum Node {
    List(Shared<Vec<Value>>),
    Tuple(SharedFrozen<Vec<Value>>),
    Dict(Shared<Dict>),
    // Always a `DictObject`, whose state is walked like a dict.
    Object(Shared<Box<dyn PickleObject>>),
}

impl Node {
    /// The node for a list, tuple, dict or `DictObject`.
    pub(crate) fn from_value(value: &Value) -> Option<Node> {
        match value {
            Value::List(s) => Some(Node::List(s.clone())),
            Value::Tuple(s) => Some(Node::Tuple(s.clone())),
            Value::Dict(s) => Some(Node::Dict(s.clone())),
            Value::Object(s) if dict_object(&**s.inner()).is_some() => Some(Node::Object(s.clone())),
            _ => None,
        }
    }

    pub(crate) fn addr(&self) -> *const () {
        match self {
            Node::List(s) => s.addr(),
            Node::Tuple(s) => s.addr(),
            Node::Dict(s) => s.addr(),
            Node::Object(s) => s.addr(),
        }
    }

    /// Call `f` with child `idx` and, in a dict or object, its key. `None`
    /// past the last child.
    pub(crate) fn with_child<R>(
        &self,
        idx: usize,
        f: impl FnOnce(Option<&HashableValue>, &Value) -> R,
    ) -> Option<R> {
        match self {
            Node::List(s) => s.inner().get(idx).map(|value| f(None, value)),
            Node::Tuple(s) => s.inner().get(idx).map(|value| f(None, value)),
            Node::Dict(s) => s.inner().as_slice().get(idx).map(|(key, value)| f(Some(key), value)),
            Node::Object(s) => {
                let object = s.inner();
                let (key, value) = dict_object(&**object)?.state().as_slice().get(idx)?;

                Some(f(Some(key), value))
            }
        }
    }

    /// Call `f` with the value under `key` in a dict or object state, or
    /// return `None` if it is missing.
    pub(crate) fn with_value_for<R>(&self, key: &HashableValue, f: impl FnOnce(&Value) -> R) -> Option<R> {
        match self {
            Node::List(_) | Node::Tuple(_) => None,
            Node::Dict(s) => s.inner().get(key).map(f),
            Node::Object(s) => {
                let object = s.inner();

                dict_object(&**object)?.state().get(key).map(f)
            }
        }
    }
}

/// The elements of a hashable tuple or frozenset.
enum Elements<'a> {
    Tuple(slice::Iter<'a, HashableValue>),
    Set(btree_set::Iter<'a, HashableValue>),
}

impl<'a> Iterator for Elements<'a> {
    type Item = &'a HashableValue;

    fn next(&mut self) -> Option<&'a HashableValue> {
        match self {
            Elements::Tuple(it) => it.next(),
            Elements::Set(it) => it.next(),
        }
    }
}

/// A value moved out of a dropped payload.
enum Orphan {
    Value(Value),
    Hashable(HashableValue),
    Entry(HashableValue, Value),
}

impl Garbage {
    fn next(&mut self) -> Option<Orphan> {
        match self {
            Garbage::Values(it) => it.next().map(Orphan::Value),
            Garbage::Hashables(it) => it.next().map(Orphan::Hashable),
            Garbage::Set(it) => it.next().map(Orphan::Hashable),
            Garbage::Entries(it) => it.next().map(|(key, value)| Orphan::Entry(key, value)),
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Garbage::Values(it) => it.len() == 0,
            Garbage::Hashables(it) => it.len() == 0,
            Garbage::Set(it) => it.len() == 0,
            Garbage::Entries(it) => it.len() == 0,
        }
    }
}

/// A tuple or `DictObject` being converted to a `HashableValue`.
struct HashFrame {
    node: Node,
    // The node's key in its parent object's state.
    key: Option<HashableValue>,
    idx: usize,
    hashed: Vec<HashableValue>,
}

impl HashFrame {
    fn push(&mut self, key: Option<HashableValue>, hashed: HashableValue) {
        let hashed = match key {
            Some(key) => HashableValue::Tuple(SharedFrozen::new(vec![key, hashed])),
            None => hashed,
        };
        self.hashed.push(hashed);
    }

    fn finish(self) -> HashableValue {
        match self.node {
            // Matches `DictObject::__hash__`: a frozenset of (key, value) tuples.
            Node::Object(_) => {
                HashableValue::FrozenSet(SharedFrozen::new(self.hashed.into_iter().collect()))
            }
            _ => HashableValue::Tuple(SharedFrozen::new(self.hashed)),
        }
    }
}

enum HashStep {
    Done(HashableValue),
    Descend(Node),
}

/// The hashable form of a value that holds no other values, or `None` for
/// containers and objects.
fn scalar_hashable(value: &Value) -> Option<HashableValue> {
    Some(match value {
        Value::None => HashableValue::None,
        Value::Bool(b) => HashableValue::Bool(*b),
        Value::I64(i) => HashableValue::I64(*i),
        Value::Int(i) => HashableValue::Int(i.clone()),
        Value::F64(f) => HashableValue::F64(*f),
        Value::Bytes(b) => HashableValue::Bytes(b.clone()),
        Value::String(s) => HashableValue::String(s.clone()),
        Value::FrozenSet(s) => HashableValue::FrozenSet(s.clone()),
        _ => return None,
    })
}

/// One step of converting a value to a `HashableValue`. `objects` holds the
/// objects being converted; meeting one again means its state contains it.
fn hash_step(
    value: &Value,
    memo: &HashMap<*const (), HashableValue>,
    objects: &HashSet<*const ()>,
) -> Result<HashStep, Error> {
    if let Some(hashed) = scalar_hashable(value) {
        return Ok(HashStep::Done(hashed));
    }
    if !matches!(value, Value::Tuple(_) | Value::Object(_)) {
        return Err(Error::Syntax(ErrorCode::ValueNotHashable));
    }
    let Some(node) = Node::from_value(value) else {
        return value.object_ref().map_or(
            Err(Error::Syntax(ErrorCode::ValueNotHashable)),
            |object| object.inner().__hash__().map(HashStep::Done),
        );
    };
    let addr = node.addr();
    if let Some(hashed) = memo.get(&addr) {
        return Ok(HashStep::Done(hashed.clone()));
    }
    if objects.contains(&addr) {
        return Err(Error::Syntax(ErrorCode::ValueNotHashable));
    }
    Ok(HashStep::Descend(node))
}

/// Convert a tuple or object to a `HashableValue` with an explicit stack.
fn hashable_tree(root: &Value) -> Result<HashableValue, Error> {
    // Converted subtrees by identity, so a shared subtree is converted once
    // and stays shared.
    let mut memo: HashMap<*const (), HashableValue> = HashMap::new();
    let mut objects: HashSet<*const ()> = HashSet::new();

    let node = match hash_step(root, &memo, &objects)? {
        HashStep::Done(hashed) => return Ok(hashed),
        HashStep::Descend(node) => node,
    };
    if let Node::Object(_) = node {
        objects.insert(node.addr());
    }
    let mut stack = vec![HashFrame {
        node,
        key: None,
        idx: 0,
        hashed: Vec::new(),
    }];

    loop {
        let Some(frame) = stack.last_mut() else {
            unreachable!("finishing the root frame returns");
        };
        let step = frame
            .node
            .with_child(frame.idx, |key, value| {
                hash_step(value, &memo, &objects).map(|step| (key.cloned(), step))
            })
            .transpose()?;
        frame.idx += 1;

        let Some((key, step)) = step else {
            let Some(done) = stack.pop() else {
                unreachable!("the frame was just read");
            };
            let addr = done.node.addr();
            objects.remove(&addr);
            let key = done.key.clone();
            let hashed = done.finish();
            let Some(parent) = stack.last_mut() else {
                return Ok(hashed);
            };
            memo.insert(addr, hashed.clone());
            parent.push(key, hashed);
            continue;
        };

        match step {
            HashStep::Done(hashed) => frame.push(key, hashed),
            HashStep::Descend(node) => {
                if let Node::Object(_) = node {
                    objects.insert(node.addr());
                }
                stack.push(HashFrame {
                    node,
                    key,
                    idx: 0,
                    hashed: Vec::new(),
                });
            }
        }
    }
}

/// Whether a value holds a NaN, or the container to search next.
enum NanStep {
    Found,
    Clean,
    Descend(Node),
}

/// One step of the NaN search. `seen` holds searched containers by identity,
/// so a shared subtree is searched once.
fn nan_step(value: &Value, seen: &mut HashSet<*const ()>) -> NanStep {
    let addr = match value {
        Value::F64(f) if f.is_nan() => return NanStep::Found,
        Value::List(s) => s.addr(),
        Value::Tuple(s) => s.addr(),
        Value::Set(s) => s.addr(),
        Value::FrozenSet(s) => s.addr(),
        Value::Dict(s) => s.addr(),
        // Object state is not searched.
        _ => return NanStep::Clean,
    };
    if !seen.insert(addr) {
        return NanStep::Clean;
    }

    let found = match value {
        Value::Set(s) => hashables_contain_nan(Elements::Set(s.inner().iter()), seen),
        Value::FrozenSet(s) => hashables_contain_nan(Elements::Set(s.inner().iter()), seen),
        _ => return Node::from_value(value).map_or(NanStep::Clean, NanStep::Descend),
    };

    if found { NanStep::Found } else { NanStep::Clean }
}

fn hashables_contain_nan(elements: Elements<'_>, seen: &mut HashSet<*const ()>) -> bool {
    let mut stack = vec![elements];
    while let Some(elements) = stack.last_mut() {
        let Some(element) = elements.next() else {
            stack.pop();
            continue;
        };
        if let HashableValue::F64(f) = element
            && f.is_nan()
        {
            return true;
        }
        if let Some((children, addr)) = hashable_children(element)
            && seen.insert(addr)
        {
            stack.push(children);
        }
    }

    false
}

fn hashable_contains_nan(value: &HashableValue, seen: &mut HashSet<*const ()>) -> bool {
    if let HashableValue::F64(f) = value {
        return f.is_nan();
    }

    match hashable_children(value) {
        Some((elements, addr)) if seen.insert(addr) => hashables_contain_nan(elements, seen),
        _ => false,
    }
}

/// A container whose height is being measured.
struct DepthFrame {
    children: DepthChildren,
    addr: *const (),
    idx: usize,
    height: usize,
}

/// What a measured container holds.
enum DepthChildren {
    Node(Node),
    // A custom object's `__reduce__` state, its one child as serde code sees
    // it; taken when measured.
    State(Option<Value>),
}

enum DepthStep {
    Height(usize),
    Descend(DepthChildren, *const ()),
}

/// One step of measuring nesting depth. `heights` holds measured containers
/// by identity; `path` the containers being measured, which a cycle meets
/// again.
fn depth_step(
    value: &Value,
    heights: &mut HashMap<*const (), usize>,
    path: &HashSet<*const ()>,
) -> DepthStep {
    let addr = match value {
        Value::List(s) => s.addr(),
        Value::Tuple(s) => s.addr(),
        Value::Set(s) => s.addr(),
        Value::FrozenSet(s) => s.addr(),
        Value::Dict(s) => s.addr(),
        Value::Object(s) => s.addr(),
        _ => return DepthStep::Height(0),
    };
    if path.contains(&addr) {
        return DepthStep::Height(0);
    }
    if let Some(&height) = heights.get(&addr) {
        return DepthStep::Height(height);
    }

    match value {
        Value::Set(s) => DepthStep::Height(set_height(addr, &s.inner(), heights)),
        Value::FrozenSet(s) => DepthStep::Height(set_height(addr, s.inner(), heights)),
        // Serde code reads a custom object by recursing into its reduce
        // state, so it is one level above that state.
        Value::Object(o) if dict_object(&**o.inner()).is_none() => {
            let state = o.inner().__reduce__().state_or_none();
            DepthStep::Descend(DepthChildren::State(Some(state)), addr)
        }
        _ => Node::from_value(value).map_or(DepthStep::Height(0), |node| {
            DepthStep::Descend(DepthChildren::Node(node), addr)
        }),
    }
}

fn set_height(
    addr: *const (),
    set: &BTreeSet<HashableValue>,
    heights: &mut HashMap<*const (), usize>,
) -> usize {
    let deepest = set
        .iter()
        .map(|element| hashable_height(element, heights))
        .max()
        .unwrap_or(0);
    heights.insert(addr, deepest + 1);

    deepest + 1
}

/// Elements and identity of a hashable tuple or frozenset.
fn hashable_children(value: &HashableValue) -> Option<(Elements<'_>, *const ())> {
    match value {
        HashableValue::Tuple(t) => Some((Elements::Tuple(t.inner().iter()), t.addr())),
        HashableValue::FrozenSet(s) => Some((Elements::Set(s.inner().iter()), s.addr())),
        _ => None,
    }
}

fn hashable_height(root: &HashableValue, heights: &mut HashMap<*const (), usize>) -> usize {
    let Some((elements, addr)) = hashable_children(root) else {
        return 0;
    };
    if let Some(&height) = heights.get(&addr) {
        return height;
    }

    let mut stack = vec![(elements, addr, 0)];
    loop {
        let Some((elements, _, deepest)) = stack.last_mut() else {
            unreachable!("finishing the root frame returns");
        };
        if let Some(element) = elements.next() {
            if let Some((child_elements, child_addr)) = hashable_children(element) {
                match heights.get(&child_addr) {
                    Some(&height) => *deepest = (*deepest).max(height),
                    None => stack.push((child_elements, child_addr, 0)),
                }
            }
            continue;
        }

        let height = *deepest + 1;
        let Some((_, done, _)) = stack.pop() else {
            unreachable!("the frame was just read");
        };
        heights.insert(done, height);
        match stack.last_mut() {
            Some((_, _, parent)) => *parent = (*parent).max(height),
            None => return height,
        }
    }
}

impl Value {
    /// Convert the value into a hashable version, if possible.  If not, return
    /// a ValueNotHashable error.
    pub fn into_hashable(self) -> Result<HashableValue, Error> {
        match self {
            Value::None => Ok(HashableValue::None),
            Value::Bool(b) => Ok(HashableValue::Bool(b)),
            Value::I64(i) => Ok(HashableValue::I64(i)),
            Value::Int(i) => Ok(HashableValue::Int(i)),
            Value::F64(f) => Ok(HashableValue::F64(f)),
            Value::Bytes(b) => Ok(HashableValue::Bytes(b)),
            Value::String(s) => Ok(HashableValue::String(s)),
            Value::FrozenSet(v) => Ok(HashableValue::FrozenSet(v)),
            Value::Tuple(ref t) => {
                // Tuples of scalars, such as most dict keys, need no walk.
                let flat: Option<Vec<HashableValue>> =
                    t.inner().iter().map(scalar_hashable).collect();
                match flat {
                    Some(items) => Ok(HashableValue::Tuple(SharedFrozen::new(items))),
                    None => hashable_tree(&self),
                }
            }
            Value::Object(_) => hashable_tree(&self),
            _ => Err(Error::Syntax(ErrorCode::ValueNotHashable)),
        }
    }

    /// Returns true if this value or any nested value contains a NaN float.
    pub fn contains_nan(&self) -> bool {
        let mut seen = HashSet::new();
        let mut stack = match nan_step(self, &mut seen) {
            NanStep::Found => return true,
            NanStep::Clean => return false,
            NanStep::Descend(node) => vec![(node, 0)],
        };

        while let Some((node, idx)) = stack.last_mut() {
            let step = node.with_child(*idx, |key, value| {
                if key.is_some_and(|key| hashable_contains_nan(key, &mut seen)) {
                    NanStep::Found
                } else {
                    nan_step(value, &mut seen)
                }
            });
            *idx += 1;
            match step {
                None => {
                    stack.pop();
                }
                Some(NanStep::Found) => return true,
                Some(NanStep::Clean) => {}
                Some(NanStep::Descend(child)) => stack.push((child, 0)),
            }
        }

        false
    }

    /// Whether containers nest more than `limit` deep. A scalar has depth 0
    /// and a container one more than its deepest key or element. A custom
    /// object is one more than its `__reduce__` state, which serde code reads.
    pub(crate) fn nests_deeper_than(&self, limit: usize) -> bool {
        // Measured once per container, however often it is referenced.
        let mut heights: HashMap<*const (), usize> = HashMap::new();
        let mut path: HashSet<*const ()> = HashSet::new();

        let (children, addr) = match depth_step(self, &mut heights, &path) {
            DepthStep::Height(height) => return height > limit,
            DepthStep::Descend(children, addr) => (children, addr),
        };
        if limit == 0 {
            return true;
        }
        path.insert(addr);
        let mut stack = vec![DepthFrame {
            children,
            addr,
            idx: 0,
            height: 0,
        }];

        while let Some(frame) = stack.last_mut() {
            let step = match &mut frame.children {
                DepthChildren::Node(node) => node.with_child(frame.idx, |key, value| {
                    let key_height = key.map_or(0, |key| hashable_height(key, &mut heights));
                    (key_height, depth_step(value, &mut heights, &path))
                }),
                DepthChildren::State(state) => state
                    .take()
                    .map(|state| (0, depth_step(&state, &mut heights, &path))),
            };
            frame.idx += 1;

            let Some((key_height, step)) = step else {
                let height = frame.height + 1;
                let addr = frame.addr;
                stack.pop();
                path.remove(&addr);
                heights.insert(addr, height);
                match stack.last_mut() {
                    Some(parent) => parent.height = parent.height.max(height),
                    None => return height > limit,
                }
                continue;
            };

            frame.height = frame.height.max(key_height);
            match step {
                DepthStep::Height(height) => frame.height = frame.height.max(height),
                DepthStep::Descend(children, addr) => {
                    // Each frame is one level, so a stack this tall already
                    // exceeds the limit.
                    if stack.len() == limit {
                        return true;
                    }
                    path.insert(addr);
                    stack.push(DepthFrame {
                        children,
                        addr,
                        idx: 0,
                        height: 0,
                    });
                }
            }
        }

        false
    }

    /// Free this value's container, moving its nested values to `garbage`,
    /// if this holds the last strong reference to it.
    fn dismantle(self, garbage: &mut Vec<Garbage>) {
        match self {
            Value::List(s) => s.dismantle(garbage),
            Value::Tuple(s) => s.dismantle(garbage),
            Value::Set(s) => s.dismantle(garbage),
            Value::FrozenSet(s) => s.dismantle(garbage),
            Value::Dict(s) => s.dismantle(garbage),
            Value::Object(s) => s.dismantle(garbage),
            // Scalars, strings, bytes and back-edges own no values.
            Value::None
            | Value::Bool(_)
            | Value::I64(_)
            | Value::Int(_)
            | Value::F64(_)
            | Value::Bytes(_)
            | Value::String(_)
            | Value::Weak(_) => {}
        }
    }
}

impl HashableValue {
    /// Returns true if this value or any nested value contains a NaN float.
    pub fn contains_nan(&self) -> bool {
        hashable_contains_nan(self, &mut HashSet::new())
    }

    /// Convert the value into its non-hashable version.  This always works.
    pub fn into_value(self) -> Value {
        match self {
            HashableValue::Tuple(t) => hashable_tuple_into_value(&t),
            other => scalar_hashable_into_value(&other),
        }
    }

    /// Free this value's container, moving its nested values to `garbage`,
    /// if this holds the last strong reference to it.
    fn dismantle(self, garbage: &mut Vec<Garbage>) {
        match self {
            HashableValue::Tuple(s) => s.dismantle(garbage),
            HashableValue::FrozenSet(s) => s.dismantle(garbage),
            // Scalars, strings and bytes own no values.
            HashableValue::None
            | HashableValue::Bool(_)
            | HashableValue::I64(_)
            | HashableValue::Int(_)
            | HashableValue::F64(_)
            | HashableValue::Bytes(_)
            | HashableValue::String(_) => {}
        }
    }
}

/// `into_value` for anything but a tuple, which is the only hashable whose
/// `Value` form differs below the top.
fn scalar_hashable_into_value(value: &HashableValue) -> Value {
    match value {
        HashableValue::None => Value::None,
        HashableValue::Bool(b) => Value::Bool(*b),
        HashableValue::I64(i) => Value::I64(*i),
        HashableValue::Int(i) => Value::Int(i.clone()),
        HashableValue::F64(f) => Value::F64(*f),
        HashableValue::Bytes(b) => Value::Bytes(b.clone()),
        HashableValue::String(s) => Value::String(s.clone()),
        HashableValue::FrozenSet(s) => Value::FrozenSet(s.clone()),
        HashableValue::Tuple(t) => hashable_tuple_into_value(t),
    }
}

fn hashable_tuple_into_value(root: &SharedFrozen<Vec<HashableValue>>) -> Value {
    // Converted tuples by identity, so a shared tuple is converted once and
    // stays shared.
    let mut memo: HashMap<*const (), Value> = HashMap::new();
    let mut stack = vec![(root.inner().iter(), root.addr(), Vec::new())];

    loop {
        let Some((elements, _, values)) = stack.last_mut() else {
            unreachable!("finishing the root frame returns");
        };
        match elements.next() {
            Some(HashableValue::Tuple(t)) => match memo.get(&t.addr()) {
                Some(value) => values.push(value.clone()),
                None => stack.push((t.inner().iter(), t.addr(), Vec::new())),
            },
            Some(other) => values.push(scalar_hashable_into_value(other)),
            None => {
                let Some((_, addr, values)) = stack.pop() else {
                    unreachable!("the frame was just read");
                };
                let value = Value::Tuple(SharedFrozen::new(values));
                let Some((_, _, parent)) = stack.last_mut() else {
                    return value;
                };
                memo.insert(addr, value.clone());
                parent.push(value);
            }
        }
    }
}

/// Drop values moved out of freed payloads. Each value's own container is
/// freed and its children moved onto `garbage` before they drop, so no drop
/// recurses.
fn free(mut garbage: Vec<Garbage>) {
    while let Some(top) = garbage.last_mut() {
        let orphan = top.next();
        // Release an exhausted parent before descending, so a chain of
        // one-element containers keeps `garbage` short.
        if top.is_empty() {
            garbage.pop();
        }

        match orphan {
            Some(Orphan::Value(value)) => value.dismantle(&mut garbage),
            Some(Orphan::Hashable(value)) => value.dismantle(&mut garbage),
            Some(Orphan::Entry(key, value)) => {
                key.dismantle(&mut garbage);
                value.dismantle(&mut garbage);
            }
            // Only an iterator pushed empty yields nothing; it is popped above.
            None => {}
        }
    }
}

fn dict_object(object: &dyn PickleObject) -> Option<&DictObject> {
    object.as_any().downcast_ref::<DictObject>()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Display,
    Debug,
}

/// A container being formatted, and the text that closes it.
struct FmtFrame {
    node: Node,
    idx: usize,
    close: &'static str,
}

/// A hashable container being formatted, and the text that closes it.
struct HashableFmtFrame<'a> {
    elements: Elements<'a>,
    first: bool,
    close: &'static str,
}

fn write_value(f: &mut fmt::Formatter<'_>, root: &Value, style: Style) -> fmt::Result {
    let mut stack: Vec<FmtFrame> = open_value(f, root, style)?.into_iter().collect();

    while let Some(frame) = stack.last_mut() {
        let first = frame.idx == 0;
        let opened = frame.node.with_child(frame.idx, |key, value| {
            if !first {
                f.write_str(", ")?;
            }
            if let Some(key) = key {
                write_hashable(f, key, style)?;
                f.write_str(": ")?;
            }
            open_value(f, value, style)
        });
        frame.idx += 1;
        match opened {
            Some(child) => stack.extend(child?),
            None => {
                f.write_str(frame.close)?;
                stack.pop();
            }
        }
    }

    Ok(())
}

/// Write a scalar, or the opening of a container and return its frame.
fn open_value(
    f: &mut fmt::Formatter<'_>,
    value: &Value,
    style: Style,
) -> Result<Option<FmtFrame>, fmt::Error> {
    // Like `RefCell`'s own Debug: a container borrowed for writing cannot be
    // read.
    let borrowed = match value {
        Value::List(s) => s.is_borrowed_mut(),
        Value::Set(s) => s.is_borrowed_mut(),
        Value::Dict(s) => s.is_borrowed_mut(),
        Value::Object(s) => s.is_borrowed_mut(),
        _ => false,
    };
    if borrowed {
        f.write_str("<borrowed>")?;
        return Ok(None);
    }

    let (node, open, close) = match (value, style) {
        (Value::List(s), Style::Display) => (Node::List(s.clone()), "[", "]"),
        (Value::List(s), Style::Debug) => (Node::List(s.clone()), "List([", "])"),
        (Value::Tuple(s), Style::Display) => {
            let close = if s.inner().len() == 1 { ", )" } else { ")" };
            (Node::Tuple(s.clone()), "(", close)
        }
        (Value::Tuple(s), Style::Debug) => (Node::Tuple(s.clone()), "Tuple([", "])"),
        (Value::Dict(s), Style::Display) => (Node::Dict(s.clone()), "{", "}"),
        (Value::Dict(s), Style::Debug) => (Node::Dict(s.clone()), "Dict({", "})"),
        (Value::Object(o), _) => return open_object(f, o, style),
        (Value::Set(s), _) => {
            write_set(f, &s.inner(), false, style)?;
            return Ok(None);
        }
        (Value::FrozenSet(s), _) => {
            write_set(f, s.inner(), true, style)?;
            return Ok(None);
        }
        (Value::Weak(_), Style::Display) => {
            f.write_str("...")?;
            return Ok(None);
        }
        (Value::Weak(w), Style::Debug) => {
            write!(f, "Weak({w:?})")?;
            return Ok(None);
        }
        (Value::None, _) => {
            f.write_str("None")?;
            return Ok(None);
        }
        (Value::Bool(b), _) => {
            write_bool(f, *b, style)?;
            return Ok(None);
        }
        (Value::I64(i), Style::Display) => {
            write!(f, "{i}")?;
            return Ok(None);
        }
        (Value::I64(i), Style::Debug) => {
            write!(f, "I64({i})")?;
            return Ok(None);
        }
        (Value::Int(i), Style::Display) => {
            write!(f, "{i}")?;
            return Ok(None);
        }
        (Value::Int(i), Style::Debug) => {
            write!(f, "Int({i})")?;
            return Ok(None);
        }
        (Value::F64(v), Style::Display) => {
            write!(f, "{v}")?;
            return Ok(None);
        }
        (Value::F64(v), Style::Debug) => {
            write!(f, "F64({v:?})")?;
            return Ok(None);
        }
        (Value::Bytes(b), _) => {
            write_bytes(f, b.inner(), style)?;
            return Ok(None);
        }
        (Value::String(s), _) => {
            write_string(f, s.inner(), style)?;
            return Ok(None);
        }
    };

    f.write_str(open)?;

    Ok(Some(FmtFrame {
        node,
        idx: 0,
        close,
    }))
}

fn open_object(
    f: &mut fmt::Formatter<'_>,
    object: &Shared<Box<dyn PickleObject>>,
    style: Style,
) -> Result<Option<FmtFrame>, fmt::Error> {
    let inner = object.inner();
    let Some(dict) = dict_object(&**inner) else {
        match style {
            Style::Display => write!(f, "{inner}")?,
            Style::Debug => write!(f, "Object({inner:?})")?,
        }
        return Ok(None);
    };

    // Matches `DictObject`'s own Display and Debug.
    let (module, class) = dict.class_info();
    let close = match style {
        Style::Display => {
            write!(f, "<{module}.{class} {{")?;
            "}>"
        }
        Style::Debug => {
            write!(
                f,
                "Object(DictObject {{ module: {module:?}, class: {class:?}, state: {{"
            )?;
            "} })"
        }
    };

    Ok(Some(FmtFrame {
        node: Node::Object(object.clone()),
        idx: 0,
        close,
    }))
}

fn write_bool(f: &mut fmt::Formatter<'_>, b: bool, style: Style) -> fmt::Result {
    match (style, b) {
        (Style::Display, true) => f.write_str("True"),
        (Style::Display, false) => f.write_str("False"),
        (Style::Debug, _) => write!(f, "Bool({b})"),
    }
}

fn write_bytes(f: &mut fmt::Formatter<'_>, bytes: &Vec<u8>, style: Style) -> fmt::Result {
    match style {
        Style::Display => write!(f, "b{bytes:?}"),
        Style::Debug => write!(f, "Bytes({bytes:?})"),
    }
}

fn write_string(f: &mut fmt::Formatter<'_>, string: &str, style: Style) -> fmt::Result {
    match style {
        Style::Display => write!(f, "{string:?}"),
        Style::Debug => write!(f, "String({string:?})"),
    }
}

fn write_set(
    f: &mut fmt::Formatter<'_>,
    set: &BTreeSet<HashableValue>,
    frozen: bool,
    style: Style,
) -> fmt::Result {
    let (open, close) = match (frozen, style) {
        (false, Style::Display) if set.is_empty() => return f.write_str("set()"),
        (false, Style::Display) => ("{", "}"),
        (false, Style::Debug) => ("Set({", "})"),
        (true, Style::Display) => ("frozenset([", "])"),
        (true, Style::Debug) => ("FrozenSet({", "})"),
    };
    f.write_str(open)?;

    let frame = HashableFmtFrame {
        elements: Elements::Set(set.iter()),
        first: true,
        close,
    };
    write_hashables(f, vec![frame], style)
}

fn write_hashable(f: &mut fmt::Formatter<'_>, value: &HashableValue, style: Style) -> fmt::Result {
    let stack = open_hashable(f, value, style)?.into_iter().collect();
    write_hashables(f, stack, style)
}

fn write_hashables<'a>(
    f: &mut fmt::Formatter<'_>,
    mut stack: Vec<HashableFmtFrame<'a>>,
    style: Style,
) -> fmt::Result {
    while let Some(frame) = stack.last_mut() {
        let Some(value) = frame.elements.next() else {
            f.write_str(frame.close)?;
            stack.pop();
            continue;
        };
        if !frame.first {
            f.write_str(", ")?;
        }
        frame.first = false;
        stack.extend(open_hashable(f, value, style)?);
    }

    Ok(())
}

/// Write a scalar, or the opening of a container and return its frame.
fn open_hashable<'a>(
    f: &mut fmt::Formatter<'_>,
    value: &'a HashableValue,
    style: Style,
) -> Result<Option<HashableFmtFrame<'a>>, fmt::Error> {
    let (elements, open, close) = match (value, style) {
        (HashableValue::Tuple(t), Style::Display) => {
            let close = if t.inner().len() == 1 { ", )" } else { ")" };
            (Elements::Tuple(t.inner().iter()), "(", close)
        }
        (HashableValue::Tuple(t), Style::Debug) => {
            (Elements::Tuple(t.inner().iter()), "Tuple([", "])")
        }
        (HashableValue::FrozenSet(s), Style::Display) => {
            (Elements::Set(s.inner().iter()), "frozenset([", "])")
        }
        (HashableValue::FrozenSet(s), Style::Debug) => {
            (Elements::Set(s.inner().iter()), "FrozenSet({", "})")
        }
        (HashableValue::None, _) => {
            f.write_str("None")?;
            return Ok(None);
        }
        (HashableValue::Bool(b), _) => {
            write_bool(f, *b, style)?;
            return Ok(None);
        }
        (HashableValue::I64(i), Style::Display) => {
            write!(f, "{i}")?;
            return Ok(None);
        }
        (HashableValue::I64(i), Style::Debug) => {
            write!(f, "I64({i})")?;
            return Ok(None);
        }
        (HashableValue::Int(i), Style::Display) => {
            write!(f, "{i}")?;
            return Ok(None);
        }
        (HashableValue::Int(i), Style::Debug) => {
            write!(f, "Int({i})")?;
            return Ok(None);
        }
        (HashableValue::F64(v), Style::Display) => {
            write!(f, "{v}")?;
            return Ok(None);
        }
        (HashableValue::F64(v), Style::Debug) => {
            write!(f, "F64({v:?})")?;
            return Ok(None);
        }
        (HashableValue::Bytes(b), _) => {
            write_bytes(f, b.inner(), style)?;
            return Ok(None);
        }
        (HashableValue::String(s), _) => {
            write_string(f, s.inner(), style)?;
            return Ok(None);
        }
    };

    f.write_str(open)?;

    Ok(Some(HashableFmtFrame {
        elements,
        first: true,
        close,
    }))
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write_value(f, self, Style::Display)
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write_value(f, self, Style::Debug)
    }
}

impl fmt::Display for HashableValue {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write_hashable(f, self, Style::Display)
    }
}

impl fmt::Debug for HashableValue {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write_hashable(f, self, Style::Debug)
    }
}

impl PartialEq for HashableValue {
    fn eq(&self, other: &HashableValue) -> bool {
        // The innermost open level lives in `cur`; `stack` only holds outer
        // levels, so comparing flat tuples never allocates.
        let mut stack: Vec<(Elements<'_>, Elements<'_>)> = Vec::new();
        let mut cur: Option<(Elements<'_>, Elements<'_>)> = None;
        let mut pair = Some((self, other));

        loop {
            if let Some((a, b)) = pair.take() {
                match shallow_hashable_eq(a, b) {
                    Compare::Equal => {}
                    Compare::Unequal => return false,
                    Compare::Descend(a, b) => {
                        if let Some(outer) = cur.replace((a, b)) {
                            stack.push(outer);
                        }
                    }
                }
            }

            let Some((a, b)) = cur.as_mut() else {
                return true;
            };
            match (a.next(), b.next()) {
                (Some(a), Some(b)) => pair = Some((a, b)),
                _ => cur = stack.pop(),
            }
        }
    }
}

fn shallow_hashable_eq<'a>(a: &'a HashableValue, b: &'a HashableValue) -> Compare<Elements<'a>> {
    use self::HashableValue::*;

    let equal = match (a, b) {
        (None, None) => true,
        (Bool(a), Bool(b)) => a == b,
        // Cross-type numeric equality, matching Python semantics
        (Bool(a), I64(b)) => (*a as i64) == *b,
        (I64(a), Bool(b)) => *a == (*b as i64),
        (I64(a), I64(b)) => a == b,
        (I64(a), Int(b)) => BigInt::from(*a) == **b,
        (Int(a), I64(b)) => **a == BigInt::from(*b),
        (Int(a), Int(b)) => a == b,
        // Float comparisons use IEEE 754 semantics (NaN != NaN, -0.0 == 0.0)
        (F64(a), F64(b)) => a == b,
        (Bool(a), F64(b)) => (*a as i64 as f64) == *b,
        (F64(a), Bool(b)) => *a == (*b as i64 as f64),
        // Use exact comparison via float_bigint_ord to avoid f64 precision loss
        (I64(a), F64(b)) => float_bigint_ord(&BigInt::from(*a), *b) == Ordering::Equal,
        (F64(a), I64(b)) => float_bigint_ord(&BigInt::from(*b), *a) == Ordering::Equal,
        (Int(a), F64(b)) => float_bigint_ord(a, *b) == Ordering::Equal,
        (F64(a), Int(b)) => float_bigint_ord(b, *a) == Ordering::Equal,
        (Bytes(a), Bytes(b)) => a == b,
        (String(a), String(b)) => a == b,
        (FrozenSet(a), FrozenSet(b)) => {
            if a.ptr_eq(b) {
                return Compare::Equal;
            }
            if a.inner().len() != b.inner().len() {
                return Compare::Unequal;
            }
            return Compare::Descend(
                Elements::Set(a.inner().iter()),
                Elements::Set(b.inner().iter()),
            );
        }
        (Tuple(a), Tuple(b)) => {
            if a.ptr_eq(b) {
                return Compare::Equal;
            }
            if a.inner().len() != b.inner().len() {
                return Compare::Unequal;
            }
            return Compare::Descend(
                Elements::Tuple(a.inner().iter()),
                Elements::Tuple(b.inner().iter()),
            );
        }
        _ => false,
    };

    equal.into()
}

impl Eq for HashableValue {}

/// Consistent with `PartialEq`: equal numbers hash alike whatever their type,
/// so `Bool`, `I64`, `Int` and integral `F64` hash as the integer they equal.
impl Hash for HashableValue {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let mut stack: Vec<Elements<'_>> = Vec::new();
        let mut next = Some(self);

        loop {
            if let Some(value) = next.take() {
                hash_shallow(value, state);
                stack.extend(hashable_children(value).map(|(elements, _)| elements));
            }

            let Some(elements) = stack.last_mut() else {
                return;
            };
            next = elements.next();
            if next.is_none() {
                stack.pop();
            }
        }
    }
}

/// Hash a value without its elements, which the caller hashes after it. A
/// container's length keeps the element sequence unambiguous.
fn hash_shallow<H: Hasher>(value: &HashableValue, state: &mut H) {
    match value {
        HashableValue::None => state.write_u8(0),
        HashableValue::Bool(b) => hash_integer(i64::from(*b), state),
        HashableValue::I64(i) => hash_integer(*i, state),
        HashableValue::Int(i) => match i.to_i64() {
            Some(i) => hash_integer(i, state),
            None => hash_big_integer(i, state),
        },
        HashableValue::F64(f) => hash_float(*f, state),
        HashableValue::Bytes(b) => {
            state.write_u8(4);
            b.inner().hash(state);
        }
        HashableValue::String(s) => {
            state.write_u8(5);
            s.inner().hash(state);
        }
        HashableValue::Tuple(t) => {
            state.write_u8(6);
            state.write_usize(t.inner().len());
        }
        // A frozenset iterates in `Ord` order and its `PartialEq` compares
        // elements in that order, so hashing them in it is consistent.
        HashableValue::FrozenSet(s) => {
            state.write_u8(7);
            state.write_usize(s.inner().len());
        }
    }
}

fn hash_integer<H: Hasher>(i: i64, state: &mut H) {
    state.write_u8(1);
    state.write_i64(i);
}

fn hash_big_integer<H: Hasher>(i: &BigInt, state: &mut H) {
    state.write_u8(2);
    i.hash(state);
}

fn hash_float<H: Hasher>(f: f64, state: &mut H) {
    // An integral float equals the integer of its value (and -0.0 equals 0).
    if f.is_finite() && f.fract() == 0.0 {
        if let Some(i) = f.to_i64() {
            return hash_integer(i, state);
        }
        if let Some(i) = BigInt::from_f64(f) {
            return hash_big_integer(&i, state);
        }
    }

    state.write_u8(3);
    state.write_u64(f.to_bits());
}

impl PartialOrd for HashableValue {
    fn partial_cmp(&self, other: &HashableValue) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Implement a (more or less) consistent ordering for `HashableValue`s
/// so that they can be added to dictionaries and sets.
///
/// Also, like in Python, numeric values with the same value (integral or not)
/// must compare equal.
///
/// For other types, we define an ordering between all types A and B so that all
/// objects of type A are always lesser than objects of type B.  This is done
/// similar to Python 2's ordering of different types.
impl Ord for HashableValue {
    fn cmp(&self, other: &HashableValue) -> Ordering {
        // As in `eq`, only levels outside the innermost one go on the heap.
        let mut stack: Vec<(Elements<'_>, Elements<'_>)> = Vec::new();
        let mut cur: Option<(Elements<'_>, Elements<'_>)> = None;
        let mut pair = Some((self, other));

        loop {
            if let Some((a, b)) = pair.take() {
                match shallow_cmp(a, b) {
                    Order::Done(Ordering::Equal) => {}
                    Order::Done(ordering) => return ordering,
                    Order::Descend(a, b) => {
                        if let Some(outer) = cur.replace((a, b)) {
                            stack.push(outer);
                        }
                    }
                }
            }

            let Some((a, b)) = cur.as_mut() else {
                return Ordering::Equal;
            };
            match (a.next(), b.next()) {
                (Some(a), Some(b)) => pair = Some((a, b)),
                (None, None) => cur = stack.pop(),
                (None, Some(_)) => return Ordering::Less,
                (Some(_), None) => return Ordering::Greater,
            }
        }
    }
}

/// Ordering of two hashables without looking inside tuples or frozensets.
enum Order<'a> {
    Done(Ordering),
    // Same-kind containers, ordered lexicographically by their elements.
    Descend(Elements<'a>, Elements<'a>),
}

fn shallow_cmp<'a>(a: &'a HashableValue, b: &'a HashableValue) -> Order<'a> {
    use self::HashableValue::*;

    let ordering = match a {
        None => match b {
            None => Ordering::Equal,
            _ => Ordering::Less,
        },
        Bool(x) => match b {
            None => Ordering::Greater,
            Bool(y) => x.cmp(y),
            I64(y) => (*x as i64).cmp(y),
            Int(y) => BigInt::from(*x as i64).cmp(y),
            F64(y) => float_ord(*x as i64 as f64, *y),
            _ => Ordering::Less,
        },
        I64(x) => match b {
            None => Ordering::Greater,
            Bool(y) => x.cmp(&(*y as i64)),
            I64(y) => x.cmp(y),
            Int(y) => BigInt::from(*x).cmp(y),
            F64(y) => float_bigint_ord(&BigInt::from(*x), *y),
            _ => Ordering::Less,
        },
        Int(x) => match b {
            None => Ordering::Greater,
            Bool(y) => x.as_ref().cmp(&BigInt::from(*y as i64)),
            I64(y) => x.as_ref().cmp(&BigInt::from(*y)),
            Int(y) => x.cmp(y),
            F64(y) => float_bigint_ord(x, *y),
            _ => Ordering::Less,
        },
        F64(x) => match b {
            None => Ordering::Greater,
            Bool(y) => float_ord(*x, *y as i64 as f64),
            I64(y) => float_bigint_ord(&BigInt::from(*y), *x).reverse(),
            Int(y) => float_bigint_ord(y, *x).reverse(),
            F64(y) => float_ord(*x, *y),
            _ => Ordering::Less,
        },
        Bytes(x) => match b {
            String(_) | FrozenSet(_) | Tuple(_) => Ordering::Less,
            Bytes(y) => x.cmp(y),
            _ => Ordering::Greater,
        },
        String(x) => match b {
            FrozenSet(_) | Tuple(_) => Ordering::Less,
            String(y) => x.cmp(y),
            _ => Ordering::Greater,
        },
        FrozenSet(x) => match b {
            Tuple(_) => Ordering::Less,
            FrozenSet(y) if x.ptr_eq(y) => Ordering::Equal,
            FrozenSet(y) => {
                return Order::Descend(
                    Elements::Set(x.inner().iter()),
                    Elements::Set(y.inner().iter()),
                );
            }
            _ => Ordering::Greater,
        },
        Tuple(x) => match b {
            Tuple(y) if x.ptr_eq(y) => Ordering::Equal,
            Tuple(y) => {
                return Order::Descend(
                    Elements::Tuple(x.inner().iter()),
                    Elements::Tuple(y.inner().iter()),
                );
            }
            _ => Ordering::Greater,
        },
    };

    Order::Done(ordering)
}

/// Total ordering for floats. Uses IEEE comparison (-0.0 == 0.0) with
/// NaN sorted after all other values for BTreeSet consistency.
fn float_ord(f: f64, g: f64) -> Ordering {
    match f.partial_cmp(&g) {
        Some(ord) => ord,
        None => match (f.is_nan(), g.is_nan()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => unreachable!(),
        },
    }
}

/// Exact ordering between a BigInt and an f64, matching CPython's
/// float_richcompare algorithm.
fn float_bigint_ord(bi: &BigInt, f: f64) -> Ordering {
    // If f is NaN or infinity, the int's magnitude is irrelevant.
    if !f.is_finite() {
        // int < +inf, int < NaN, int > -inf
        return if f < 0.0 {
            Ordering::Greater
        } else {
            Ordering::Less
        };
    }

    let fsign: i32 = if f == 0.0 {
        0
    } else if f < 0.0 {
        -1
    } else {
        1
    };
    let isign: i32 = match bi.sign() {
        Sign::Minus => -1,
        Sign::Plus => 1,
        Sign::NoSign => 0,
    };

    // Different signs determine the outcome immediately.
    if isign != fsign {
        return isign.cmp(&fsign);
    }

    // Both zero.
    if isign == 0 {
        return Ordering::Equal;
    }

    // Same sign. Compare bit counts.
    let nbits = bi.bits();

    if nbits <= 48 {
        // Safe to convert to f64 without precision loss.
        if let Some(bi_f) = bi.to_f64() {
            return bi_f.partial_cmp(&f).unwrap_or(Ordering::Equal);
        }
    }

    // Use integer_decode to get the exact mantissa and exponent.
    // f = sign * mantissa * 2^exponent, where mantissa is a u64.
    let (mantissa, exponent, _sign) = Float::integer_decode(f.abs());

    // Number of significant bits in the mantissa.
    let mantissa_bits = 64 - mantissa.leading_zeros() as i64;
    // Number of bits before the radix point in the float.
    let float_nbits = mantissa_bits + exponent as i64;

    if float_nbits < nbits as i64 {
        // Float has fewer bits; int is larger in magnitude.
        return if isign > 0 {
            Ordering::Greater
        } else {
            Ordering::Less
        };
    }
    if float_nbits > nbits as i64 {
        // Float has more bits; float is larger in magnitude.
        return if isign > 0 {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }

    // Same number of bits. Construct exact BigInt representation of the float
    // and compare. f = mantissa * 2^exponent (for the absolute value).
    let float_as_bigint = if exponent >= 0 {
        BigInt::from(mantissa) << exponent as u64
    } else {
        // Float has a fractional part. Shift the int up instead so we
        // compare mantissa vs (int << -exponent), avoiding fractions.
        let shift = (-exponent) as u64;
        let ww = bi.abs() << shift;
        // We want bi.cmp(f), i.e. (int << shift).cmp(mantissa)
        let magnitude_ord = ww.cmp(&BigInt::from(mantissa));
        return if isign < 0 {
            magnitude_ord.reverse()
        } else {
            magnitude_ord
        };
    };

    // We want bi.cmp(f), i.e. bi.abs().cmp(float_as_bigint)
    let magnitude_ord = bi.abs().cmp(&float_as_bigint);
    if isign < 0 {
        magnitude_ord.reverse()
    } else {
        magnitude_ord
    }
}
