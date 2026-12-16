// Copyright (c) 2015-2021 Georg Brandl.  Licensed under the Apache License,
// Version 2.0 <LICENSE-APACHE or http://www.apache.org/licenses/LICENSE-2.0>
// or the MIT license <LICENSE-MIT or http://opensource.org/licenses/MIT>, at
// your option. This file may not be copied, modified, or distributed except
// according to those terms.

//! Serialization and deserialization for Python's pickle format
//!
//! # Pickle format
//!
//! Please see the [Python docs](http://docs.python.org/library/pickle) for
//! details on the Pickle format.
//!
//! This crate supports all Pickle protocols (0 to 5) when reading, and writing
//! protocol 2 (compatible with Python 2 and 3), or protocol 3 (compatible with
//! Python 3 only).
//!
//! # Supported types
//!
//! Pickle is very powerful.  It is capable of serializing pretty arbitrary
//! graphs of Python objects, with most custom classes being serialized out
//! of the box.  The serde functions (`from_*`, `to_*`) support Python's
//! built-in types that map easily to Rust constructs:
//!
//! * None
//! * Boolean (Rust `bool`)
//! * Integers (Rust `i64` or bigints from num)
//! * Floats (Rust `f64`)
//! * Bytes objects and bytearrays (see below)
//! * (Unicode) strings (Rust `String`)
//! * Lists and tuples (Rust sequences such as `Vec<T>`)
//! * Sets and frozensets (Rust sets such as `HashSet<T>`)
//! * Dictionaries (Rust maps such as `HashMap<K, V>`)
//!
//! Class instances deserialize as their state.
//!
//! The [`Value`] functions (`value_from_*`, `value_to_*`) keep more of the
//! pickled object graph:
//!
//! * An object referenced several times in the pickle is decoded once and
//!   shared (`Rc`) between its references, instead of being copied.
//! * A recursive structure decodes with its back-edge as [`Value::Weak`].
//! * A class instance decodes as [`Value::Object`], built by the
//!   [`ObjectFactory`] in [`DeOptions`] or, by default, as a
//!   [`object::DictObject`] holding its state.  Instances in protocol 0 and 1
//!   pickles decode as their state dict unless an object factory or
//!   [`DeOptions::replace_reconstructor_objects_structures`] is set.
//!
//! *Note on enums:* Enum variants are serialized as mappings `{name: data}`
//! (or a plain string for unit variants), which is the representation
//! selected by e.g. `serde_json`.  [`SerOptions::compat_enum_repr`] selects
//! tuples `(name, [data])` instead.  On deserialization, both forms are
//! accepted.
//!
//! *Note on bytes objects:* when deserializing bytes objects, you have to use a
//! Rust wrapper type that enables deserialization from the serde data model's
//! "bytes" type.  The [`serde_bytes`](https://docs.serde.rs/serde_bytes/) crate
//! provides such wrappers.
//!
//! Likewise, `Vec<u8>`, `[u8; N]` and `&[u8]` are treated as sequences when
//! serializing.  This means that they will be serialized as a tuple or list of
//! integers unless you use one of the wrappers in `serde_bytes`.
//!
//! # Unsupported features
//!
//! - Persistent IDs (`PERSID`, `BINPERSID`), which refer to objects stored
//!   outside the pickle, such as PyTorch tensor storage.
//! - The extension registry (`EXT1`, `EXT2`, `EXT4`).
//! - Out-of-band buffers from protocol 5 (`NEXT_BUFFER`, `READONLY_BUFFER`).
//! - Calls to arbitrary callables through `REDUCE`. Only the builtins this
//!   crate knows, class instances and an [`ObjectFactory`] are supported;
//!   other calls are unresolved globals.
//!
//! # Exported API
//!
//! The library exports generic serde (de)serializing functions `to_*` and
//! `from_*`.  It also exports functions that produce or take only the specific
//! `Value` struct exposed by this library, which supports all built-in Python
//! types (notably, long integers and sets, which serde's generic types don't
//! handle).  These functions, called `value_from_*` and `value_to_*`, will
//! correctly (un)pickle these types.
//!
//! # Minimum Supported Rust Version
//!
//! The minimum supported version of the toolchain is 1.88.

pub use self::ser::SerOptions;
pub use self::ser::Serializer;
pub use self::ser::to_vec;
pub use self::ser::to_writer;
pub use self::ser::value_to_vec;
pub use self::ser::value_to_writer;

pub use self::de::DeOptions;
pub use self::de::Deserializer;
pub use self::de::DroppedEntry;
pub use self::de::from_iter;
pub use self::de::from_reader;
pub use self::de::from_slice;
pub use self::de::value_from_iter;
pub use self::de::value_from_reader;
pub use self::de::value_from_slice;

pub use self::value::Dict;
pub use self::value::HashableValue;
pub use self::value::Value;
pub use self::value::WeakValue;
pub use self::value::from_value;
pub use self::value::to_value;

pub use self::error::Error;
pub use self::error::ErrorCode;
pub use self::error::Result;
pub use self::object::ObjectConstructionInfo;
pub use self::object::ObjectFactory;
pub use self::object::PickleObject;
pub use self::object::ReduceResult;
pub use num_bigint;
pub use num_traits;

#[macro_use]
mod variant_accessors;
mod consts;
pub mod de;
pub mod error;
pub mod object;
pub mod ser;
pub mod value;
mod value_impls;

#[cfg(test)]
#[path = "../test/mod.rs"]
mod test;
