pickled
=======

pickled is a fork of [serde-pickle](https://crates.io/crates/serde-pickle). See [Differences from serde-pickle](#differences-from-serde-pickle) below.

[![Latest Version](https://img.shields.io/crates/v/pickled.svg)](https://crates.io/crates/pickled)

[Documentation](https://docs.rs/pickled)

This crate is a Rust library for parsing and generating Python pickle
streams. It is built upon [Serde](https://github.com/serde-rs/serde), a high
performance generic serialization framework.

Installation
============

To add this crate to your project, along with serde, simply run:

```
cargo add pickled serde
```

Usage
=====

As with other serde serialization implementations, this library provides
toplevel functions for simple en/decoding of supported objects.

Example:

```rust
use std::collections::BTreeMap;

fn main() {
    let mut map = BTreeMap::new();
    map.insert("x".to_string(), 1.0);
    map.insert("y".to_string(), 2.0);

    // Serialize the map into a pickle stream.
    // The second argument are serialization options.
    let serialized = pickled::to_vec(&map, Default::default()).unwrap();

    // Deserialize the pickle stream back into a map.
    // Because we compare it to the original `map` below, Rust infers
    // the type of `deserialized` and lets serde work its magic.
    // The second argument are additional deserialization options.
    let deserialized = pickled::from_slice(&serialized, Default::default()).unwrap();
    assert_eq!(map, deserialized);
}
```

Serializing and deserializing structs and enums that implement the
serde-provided traits is supported, and works analogous to other crates
(using `serde_derive`).

What's new in this fork
=======================

The examples below use `value_from_slice`, which decodes into this crate's
`Value` enum (preserving Python types serde's data model can't express, like
big integers and sets). `DeOptions` configures how decoding behaves.

Ergonomic value access
----------------------

Every `Value` (and `HashableValue`) variant gets generated accessor methods,
specifically to avoid `match` soup. Each variant `foo` gives you
`is_foo()`, `foo()` / `foo_ref()` / `foo_mut()` (returning an `Option`),
`unwrap_foo()`, `foo_or(err)`, and more.

```rust
use pickled::{value_from_slice, DeOptions, Value};

let value: Value = value_from_slice(&data, DeOptions::new()).unwrap();

// list_ref() -> Option<&Shared<Vec<Value>>>; inner() borrows the contents.
if let Some(items) = value.list_ref() {
    for item in items.inner().iter() {
        println!("{item}");
    }
}
```

Decoding byte strings
---------------------

By default byte strings stay as `Value::Bytes`. `decode_strings()` turns
valid UTF-8 (then latin-1, which always succeeds) into `Value::String`.

```rust
use pickled::{value_from_slice, DeOptions};

let value = value_from_slice(&data, DeOptions::new().decode_strings()).unwrap();
```

With the `encoding` feature you can add more encodings as fallbacks, tried
after UTF-8 but before latin-1:

```rust
use pickled::{value_from_slice, DeOptions};

let opts = DeOptions::new()
    .decode_utf8()
    .decode_encoding(encoding_rs::WINDOWS_1251);
let value = value_from_slice(&data, opts).unwrap();
```

Custom Python objects
---------------------

Class instances decode as `Value::Object`, which holds a `DictObject` with the instance's module, class name and state. Instances in protocol 0 and 1 pickles decode as a plain dict of their state, unless you opt in:

```rust
use pickled::{value_from_slice, DeOptions};

let opts = DeOptions::new().replace_reconstructor_objects_structures();
let value = value_from_slice(&data, opts).unwrap();
```

To map specific classes onto your own Rust types, implement `PickleObject` and register an `ObjectFactory` via `DeOptions::object_factory`. [examples/custom_objects.rs](examples/custom_objects.rs) shows all three approaches: the default `DictObject`, a custom Rust type that can be pickled again, and plain serde structs.

Unhashable keys
---------------

A dict key or set item that `HashableValue` can't represent is an error by default. Some producers put such keys in their data anyway. `drop_unhashable_keys()` drops those entries and records each one, so you can see what was lost:

```rust
use pickled::{DeOptions, Deserializer};

let mut de = Deserializer::new(&data[..], DeOptions::new().drop_unhashable_keys());
let value = de.deserialize_value().unwrap();
for entry in de.dropped_entries() {
    println!("dropped {} from {}", entry.key, entry.container);
}
```

Recursive structures
--------------------

Self-referential objects (a list that contains itself, say) unpickle without
looping. The back-edge becomes a `Value::Weak`, which you can follow with
`upgrade()`. Pass `.replace_recursive_structures()` to `DeOptions` to replace
back-edges with `None` instead.

```rust
use pickled::{value_from_slice, DeOptions, Value};

let value = value_from_slice(&data, DeOptions::new()).unwrap();

if let Some(list) = value.list_ref() {
    if let Some(Value::Weak(back)) = list.inner().last() {
        let _target = back.upgrade(); // Option<Value> back into the list
    }
}
```

Deeply nested data
------------------

Decoding, comparing, printing, writing and dropping a `Value` use explicit stacks, so data nested a million levels deep doesn't overflow the stack. Serde-based code still recurses: typed decoding with `from_*`, `from_value`, and `impl Serialize for Value`. If you feed it untrusted input, cap the nesting depth:

```rust
use pickled::{from_slice, DeOptions};

let opts = DeOptions::new().max_depth(128);
let value: serde_json::Value = from_slice(&data, opts).unwrap();
```

Differences from serde-pickle
=============================

The entry points are the same: `from_*`, `to_*`, `value_from_*`, `value_to_*`, `DeOptions` and `SerOptions`. Code that decodes into its own serde types usually only needs the crate name changed. Code that works with `Value` needs more changes, listed below.

Memory use
----------

On a large file from a video game, peak memory while decoding dropped from about 20 GiB with serde-pickle to about 800 MiB with pickled.

Each input below was decoded with `value_from_slice`. Peak is the most heap in use during the decode. Retained is the heap the decoded value keeps. Neither counts the input buffer.

Synthetic inputs show where the savings come from:

| Input | serde-pickle 1.2 peak (MiB) | pickled 2.0 peak (MiB) | serde-pickle 1.2 retained (MiB) | pickled 2.0 retained (MiB) |
|---|---|---|---|---|
| 2M integers | 62.5 | 46.9 | 62.5 | 46.9 |
| 500k distinct strings | 83.4 | 74.1 | 42.8 | 58.0 |
| 200k small dicts | 200.3 | 184.4 | 200.3 | 114.5 |
| 100k references to 500 lists | 614.3 | 5.3 | 614.3 | 5.2 |
| 100k references to 500 dicts | error | 4.8 | error | 4.1 |

- serde-pickle copies a shared list once per reference. It fails on a shared dict that holds strings or other containers.
- pickled retains more for distinct strings, because each string is its own reference-counted allocation.

Real-world pickles, decoded with `replace_unresolved_globals` because most of them reference classes from numpy and other libraries:

| Input | serde-pickle 1.2 peak (MiB) | pickled 2.0 peak (MiB) | serde-pickle 1.2 retained (MiB) | pickled 2.0 retained (MiB) |
|---|---|---|---|---|
| [CIFAR-10](https://www.cs.toronto.edu/~kriz/cifar.html) test batch | 34.4 | 34.2 | 33.5 | 33.6 |
| [networkx](https://networkx.org) graph of [SNAP email-Enron](https://snap.stanford.edu/data/email-Enron.html) | 65.0 | 45.4 | 61.0 | 30.5 |
| [NLTK](https://www.nltk.org) averaged perceptron tagger | 77.9 | 38.2 | 69.7 | 27.2 |
| NLTK named entity chunker | 63.5 | 97.3 | 37.5 | 36.4 |
| NLTK Punkt sentence tokenizer | error | 4.0 | error | 2.5 |
| [scikit-learn](https://scikit-learn.org) TF-IDF vectorizer fitted on 20 Newsgroups | 26.0 | 25.9 | 17.0 | 16.0 |

- The CIFAR-10 batch is one large numpy array, so both crates hold about the same bytes.
- The networkx graph shares each edge's attribute dict between both endpoints, which pickled keeps as one dict.
- pickled peaks higher on the named entity chunker, which holds a 150,000-entry dict keyed by tuples.
- serde-pickle can't decode the Punkt tokenizer, which fills a `collections.defaultdict`.
- Decoding speed is about the same or faster.

Pathological inputs, with each decode capped at 4 GiB of heap:

| Input | serde-pickle 1.2 peak (MiB) | pickled 2.0 peak (MiB) | serde-pickle 1.2 retained (MiB) | pickled 2.0 retained (MiB) |
|---|---|---|---|---|
| One 1 KiB string referenced 1M times | 1007.8 | 23.5 | 1007.8 | 23.4 |
| One 1 MiB bytes object referenced 5,000 times | over 4096 | 2.2 | over 4096 | 2.2 |
| A 1 KiB string memoized 4M times | over 4096 | 128.0 | over 4096 | 0.0 |
| 40 levels of `[x, x]` (2^40 leaves) | error | 0.0 | error | 0.0 |
| Lists nested 100,000 deep | stack overflow | 24.0 | stack overflow | 13.7 |
| Dicts nested 100,000 deep | stack overflow | 22.7 | stack overflow | 8.4 |
| Tuples nested 100,000 deep through MARK | stack overflow | 36.7 | stack overflow | 15.3 |
| Tuples nested 5,000 deep | 0.2 | 1.4 | 0.2 | 0.3 |

Both crates reject length fields that claim gigabytes of data without allocating them, and both handle sparse memo ids near 2^32.

To reproduce:

```
python3 benches/data/genmemdata.py
python3 benches/data/download_real_world_pickles.py
cargo build --release --example mem_compare
target/release/examples/mem_compare target/memdata/*.pickle target/memdata/pathological/*.pickle
target/release/examples/mem_compare --replace-globals target/memdata/real_world/*.pickle
```

The download script fetches about 200 MB and installs networkx and scikit-learn into a virtual environment under `target/memdata`.

Decoding
--------

| Input | serde-pickle 1.2 | pickled 2.0 |
|---|---|---|
| An object referenced more than once | A separate copy for each reference | Decoded once and shared |
| A dict or tuple referenced twice that holds strings or other containers | Error: recursive structure found | Shared |
| The same class instance referenced twice | Later references become an empty dict | Shared |
| A recursive structure | Error, or `None` with `replace_recursive_structures` | A `Value::Weak` back-edge, or `None` with `replace_recursive_structures` |
| A class instance | Its state as a dict | `Value::Object` (see above) |
| Dict key order | Sorted by key | Insertion order, as in Python |
| Python 2 byte strings with `decode_strings` | UTF-8, or an error | UTF-8, then latin-1. `decode_utf8`, `decode_latin1` and the `encoding` feature give finer control. |
| An unhashable dict key or set item | Error | Error, or dropped and recorded with `drop_unhashable_keys` |
| `collections.defaultdict`, `OrderedDict` or `Counter` | Error, or `None` with `replace_unresolved_globals` | A plain dict |
| Data nested 100,000 levels deep | Stack overflow | Decodes. `max_depth` bounds it for serde code. |

Encoding is unchanged for plain data. A value shared between several places is written once per place, so sharing doesn't survive a round trip.

Moving from serde-pickle
------------------------

- Depend on `pickled = "2"`. `use pickled as serde_pickle;` keeps your existing paths working.
- pickled needs Rust 1.88 or newer.
- Container payloads are wrapped in `Shared` or `SharedFrozen`. Borrow them with `inner()`, take them with `into_raw_or_cloned()`, and build them with `.into()`: `Value::List(vec![Value::I64(1)].into())`.
- Dicts are `pickled::Dict` instead of `BTreeMap`. Like Python dicts, they keep insertion order rather than sorting by key. `Dict` supports `get`, `insert`, iteration and `collect()`.
- `Value` uses `Rc`, so it is not `Send` or `Sync`. `Value::clone()` is cheap and shares containers with the original.
- `HashableValue` compares numbers the way CPython does, so `1`, `1.0` and a big integer `1` are equal.
- `DeOptions::keep_restore_state` is removed. Constructor arguments of class instances are not kept.
- `ErrorCode::Recursive` is removed, because recursive structures decode instead of failing.
- `Value`, `HashableValue`, `Error` and `ErrorCode` are `#[non_exhaustive]`, so a `match` on them needs a wildcard arm.
