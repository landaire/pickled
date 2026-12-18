# Changelog

## 2.0.1 - Dec 2026

- Decode dicts faster and with a lower peak: small dicts no longer build a
  hash index while decoding, the index uses foldhash, and an object's state
  dict is moved into it rather than rehashed.

## 2.0.0 - Dec 2026

First release as `pickled`, forked from serde-pickle 1.1.1. See "Differences
from serde-pickle" in the README for migration notes.

- `Value` containers are reference counted. Objects referenced several times
  in a pickle are decoded once and shared, which greatly reduces memory use.
- Dicts keep Python's insertion order when decoding and encoding, instead of
  being sorted by key. `HashableValue` implements `Hash`.
- Recursive structures decode with a `Value::Weak` back-edge instead of
  erroring. Add `DeOptions::replace_recursive_structures` to decode the
  back-edge as `None`.
- Class instances decode as `Value::Object`. Add `PickleObject`,
  `ObjectFactory` and `DeOptions::object_factory` to map classes onto your own
  types, and `DeOptions::replace_reconstructor_objects_structures` for
  protocol 0 and 1 instances.
- Add `DeOptions::decode_utf8`, `decode_latin1`, and with the `encoding`
  feature, `decode_encoding` and `decode_encodings`. `decode_strings` falls
  back to latin-1 instead of erroring.
- Add `DeOptions::drop_unhashable_keys` and `Deserializer::dropped_entries`.
- Add generated accessor methods on `Value` and `HashableValue`.
- Implement `serde::Serialize` for `Value` and `HashableValue`.
- `HashableValue` compares numbers the way CPython does.
- `Deserializer::reset_memo` also releases values cached from earlier pickles.
- Recognize the Python 3 spelling `copyreg._reconstructor`.
- Decode `collections.defaultdict`, `OrderedDict` and `Counter` as dicts.
- Decoding, comparing, printing, writing and dropping values no longer
  recurse, so deeply nested data cannot overflow the stack. Add
  `DeOptions::max_depth` to bound the nesting that serde-based code sees.
- Remove `ErrorCode::Recursive`.
- `Value`, `HashableValue`, `WeakValue`, `Error`, `ErrorCode`, `PickleProto`,
  `DroppedEntry` and `ObjectConstructionInfo` are `#[non_exhaustive]`.
- Update to num-bigint 0.5 and iter-read 1.1, which appear in the public API.
- Require Rust 1.88.

## 1.1.1 - May 2022

- Speed up deserializing, and add more benchmarks (#21).

## 1.1 - Sep 2021

- Add `Deserializer::reset_memo()` (#18).
- Support objects reduced to integers via `__reduce__` (#17).

## 1.0 - Sep 2021

- Require Rust 1.41.
- Support deserializing Pickle protocol 5.
- Add `DeOptions` and `SerOptions` struct for selecting options when
  deserializing and serializing.  `SerOptions` replaces the `use_proto_3`
  boolean flag for serializer functions.
- Add a `DeOptions` flag for replacing unresolvable globals by `None` (#13).
- Change default enum serialization to the "standard" representation chosen by
  e.g. `serde_json` and `serde_yaml`, using dictionaries. Add a `DeOptions`
  flag for switching back to the old representation (#9).

## 0.6 - Jan 2020

- Update to Rust 2018.
- Require Rust 1.31.

## 0.5 - Mar 2019

- Support deserializing many custom classes, by replacing them with their
  attribute dictionary.

## 0.4 - May 2017

- Update to Serde 1.0.
- Support deserializing bytes.

## 0.3 - Jan 2017

- Update to Serde 0.9.

## 0.2 - Jul 2016

- Update to Serde 0.8.

## 0.1 - Apr 2016

- Initial release.
