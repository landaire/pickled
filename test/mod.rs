// Copyright (c) 2015-2021 Georg Brandl.  Licensed under the Apache License,
// Version 2.0 <LICENSE-APACHE or http://www.apache.org/licenses/LICENSE-2.0>
// or the MIT license <LICENSE-MIT or http://opensource.org/licenses/MIT>, at
// your option. This file may not be copied, modified, or distributed except
// according to those terms.

mod arby;

macro_rules! pyobj {
    (n=None)     => { Value::None };
    (b=True)     => { Value::Bool(true) };
    (b=False)    => { Value::Bool(false) };
    (i=$i:expr)  => { Value::I64($i) };
    (ii=$i:expr) => { Value::Int(Box::new($i.clone())) };
    (f=$f:expr)  => { Value::F64($f) };
    (bb=$b:expr) => { Value::Bytes(crate::value::SharedFrozen::new($b.to_vec())) };
    (s=$s:expr)  => { Value::String(crate::value::SharedFrozen::new($s.to_string())) };
    (t=($($m:ident=$v:tt),*))  => { Value::Tuple(crate::value::SharedFrozen::new(vec![$(pyobj!($m=$v)),*])) };
    (l=[$($m:ident=$v:tt),*])  => { Value::List(crate::value::Shared::new(vec![$(pyobj!($m=$v)),*])) };
    (ss=($($m:ident=$v:tt),*)) => { Value::Set(crate::value::Shared::new(BTreeSet::from_iter(vec![$(hpyobj!($m=$v)),*]))) };
    (fs=($($m:ident=$v:tt),*)) => { Value::FrozenSet(crate::value::SharedFrozen::new(BTreeSet::from_iter(vec![$(hpyobj!($m=$v)),*]))) };
    (d={$($km:ident=$kv:tt => $vm:ident=$vv:tt),*}) => {
        Value::Dict(crate::value::Shared::new(crate::value::Dict::from_iter(vec![$((hpyobj!($km=$kv),
                                                pyobj!($vm=$vv))),*]))) };
}

macro_rules! hpyobj {
    (n=None)     => { HashableValue::None };
    (b=True)     => { HashableValue::Bool(true) };
    (b=False)    => { HashableValue::Bool(false) };
    (i=$i:expr)  => { HashableValue::I64($i) };
    (ii=$i:expr) => { HashableValue::Int(Box::new($i.clone())) };
    (f=$f:expr)  => { HashableValue::F64($f) };
    (bb=$b:expr) => { HashableValue::Bytes(crate::value::SharedFrozen::new($b.to_vec())) };
    (s=$s:expr)  => { HashableValue::String(crate::value::SharedFrozen::new($s.to_string())) };
    (t=($($m:ident=$v:tt),*))  => { HashableValue::Tuple(crate::value::SharedFrozen::new(vec![$(hpyobj!($m=$v)),*])) };
    (fs=($($m:ident=$v:tt),*)) => { HashableValue::FrozenSet(crate::value::SharedFrozen::new(BTreeSet::from_iter(vec![$(hpyobj!($m=$v)),*]))) };
}

mod struct_tests {
    use crate::HashableValue;
    use crate::SerOptions;
    use crate::Value;
    use crate::from_slice;
    use crate::from_value;
    use crate::to_value;
    use crate::to_vec;
    use crate::value_from_slice;
    use crate::value_to_vec;
    use serde::de;
    use serde::ser;
    use serde_derive::Deserialize;
    use serde_derive::Serialize;
    use std::collections::BTreeMap;
    use std::fmt;
    use std::iter::FromIterator;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Inner {
        a: (),
        b: usize,
        c: Vec<String>,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Outer {
        inner: Vec<Inner>,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Unit;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Newtype(i32);

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Tuple(i32, bool);

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    enum Animal {
        Dog,
        AntHive(Vec<String>),
        Frog(String, Vec<isize>),
        Cat { age: usize, name: String },
    }

    fn test_encode_ok<T>(value: T, target: Value)
    where
        T: PartialEq + ser::Serialize,
    {
        // Test serialization via pickle.
        let vec = to_vec(&value, Default::default()).unwrap();
        let py_val: Value = value_from_slice(&vec, Default::default()).unwrap();
        assert_eq!(py_val, target);
        // Test direct serialization to Value.
        let py_val: Value = to_value(&value).unwrap();
        assert_eq!(py_val, target);
    }

    fn test_encode_ok_with_opt<T>(value: T, target: Value, options: SerOptions)
    where
        T: PartialEq + ser::Serialize,
    {
        let vec = to_vec(&value, options).unwrap();
        let py_val: Value = value_from_slice(&vec, Default::default()).unwrap();
        assert_eq!(py_val, target);
    }

    fn test_decode_ok<'de, T>(pyvalue: Value, target: T)
    where
        T: PartialEq + fmt::Debug + de::Deserialize<'de>,
    {
        // Test deserialization from pickle.
        let vec = value_to_vec(&pyvalue, Default::default()).unwrap();
        let val: T = from_slice(&vec, Default::default()).unwrap();
        assert_eq!(val, target);
        // Test direct deserialization from Value.
        let val: T = from_value(pyvalue).unwrap();
        assert_eq!(val, target);
    }

    #[test]
    fn encode_types() {
        test_encode_ok((), pyobj!(n = None));
        test_encode_ok(true, pyobj!(b = True));
        test_encode_ok(None::<i32>, pyobj!(n = None));
        test_encode_ok(Some(false), pyobj!(b = False));
        test_encode_ok(10000000000_i64, pyobj!(i = 10000000000));
        test_encode_ok(4.5_f64, pyobj!(f = 4.5));
        test_encode_ok('ä', pyobj!(s = "ä"));
        test_encode_ok("string", pyobj!(s = "string"));
        // serde doesn't encode into bytes...
        test_encode_ok(&b"\x00\x01"[..], pyobj!(l = [i = 0, i = 1]));
        test_encode_ok(vec![1, 2, 3], pyobj!(l = [i = 1, i = 2, i = 3]));
        test_encode_ok((1, 2, 3), pyobj!(t = (i = 1, i = 2, i = 3)));
        test_encode_ok(&[1, 2, 3][..], pyobj!(l = [i = 1, i = 2, i = 3]));
        // serde 1.0: fixed-size arrays are now tuples...
        test_encode_ok([1, 2, 3], pyobj!(t = (i = 1, i = 2, i = 3)));
        test_encode_ok(
            BTreeMap::from_iter(vec![(1, 2), (3, 4)]),
            pyobj!(d={i=1 => i=2, i=3 => i=4}),
        );
    }

    #[test]
    fn encode_struct() {
        test_encode_ok(Unit, pyobj!(n = None));
        test_encode_ok(Newtype(42), pyobj!(i = 42));
        test_encode_ok(Tuple(42, false), pyobj!(t = (i = 42, b = False)));
        test_encode_ok(
            Inner {
                a: (),
                b: 32,
                c: vec!["doc".into()],
            },
            pyobj!(d={s="a" => n=None, s="b" => i=32,
                                 s="c" => l=[s="doc"]}),
        );
    }

    #[test]
    fn encode_enum() {
        test_encode_ok(Animal::Dog, pyobj!(s = "Dog"));
        test_encode_ok(
            Animal::AntHive(vec!["ant".into(), "aunt".into()]),
            pyobj!(d={s="AntHive" => l=[s="ant", s="aunt"]}),
        );
        test_encode_ok(
            Animal::Frog("Henry".into(), vec![1, 5]),
            pyobj!(d={s="Frog" => l=[s="Henry", l=[i=1, i=5]]}),
        );
        test_encode_ok(
            Animal::Cat {
                age: 5,
                name: "Molyneux".into(),
            },
            pyobj!(d={s="Cat" => d={s="age" => i=5, s="name" => s="Molyneux"}}),
        );
    }

    #[test]
    fn encode_enum_compat() {
        test_encode_ok_with_opt(
            Animal::Dog,
            pyobj!(t = (s = "Dog")),
            SerOptions::new().compat_enum_repr(),
        );
        test_encode_ok_with_opt(
            Animal::AntHive(vec!["ant".into(), "aunt".into()]),
            pyobj!(t = (s = "AntHive", l = [s = "ant", s = "aunt"])),
            SerOptions::new().compat_enum_repr(),
        );
        test_encode_ok_with_opt(
            Animal::Frog("Henry".into(), vec![1, 5]),
            pyobj!(t = (s = "Frog", l = [s = "Henry", l = [i = 1, i = 5]])),
            SerOptions::new().compat_enum_repr(),
        );
        test_encode_ok_with_opt(
            Animal::Cat {
                age: 5,
                name: "Molyneux".into(),
            },
            pyobj!(t=(s="Cat", d={s="age" => i=5, s="name" => s="Molyneux"})),
            SerOptions::new().compat_enum_repr(),
        );
    }

    #[test]
    fn decode_types() {
        test_decode_ok(pyobj!(n = None), ());
        test_decode_ok(pyobj!(b = True), true);
        test_decode_ok(pyobj!(b = True), Some(true));
        test_decode_ok::<Option<bool>>(pyobj!(n = None), None);
        test_decode_ok(pyobj!(i = 10000000000), 10000000000_i64);
        test_decode_ok(pyobj!(f = 4.5), 4.5_f64);
        test_decode_ok(pyobj!(s = "ä"), 'ä');
        test_decode_ok(pyobj!(s = "string"), String::from("string"));
        // Vec<u8> doesn't decode from serde bytes...
        test_decode_ok(pyobj!(bb = b"bytes"), String::from("bytes"));
        test_decode_ok(pyobj!(l = [i = 1, i = 2, i = 3]), vec![1, 2, 3]);
        test_decode_ok(pyobj!(t = (i = 1, i = 2, i = 3)), (1, 2, 3));
        test_decode_ok(pyobj!(l = [i = 1, i = 2, i = 3]), [1, 2, 3]);
        test_decode_ok(
            pyobj!(d={i=1 => i=2, i=3 => i=4}),
            BTreeMap::from_iter(vec![(1, 2), (3, 4)]),
        );
    }

    #[test]
    fn decode_struct() {
        test_decode_ok(pyobj!(n = None), Unit);
        test_decode_ok(pyobj!(i = 42), Newtype(42));
        test_decode_ok(pyobj!(t = (i = 42, b = False)), Tuple(42, false));
        test_decode_ok(
            pyobj!(d={s="a" => n=None, s="b" => i=32, s="c" => l=[s="doc"]}),
            Inner {
                a: (),
                b: 32,
                c: vec!["doc".into()],
            },
        );
    }

    #[test]
    fn decode_enum() {
        // tuple representation
        test_decode_ok(pyobj!(t = (s = "Dog")), Animal::Dog);
        test_decode_ok(
            pyobj!(t = (s = "AntHive", l = [s = "ant", s = "aunt"])),
            Animal::AntHive(vec!["ant".into(), "aunt".into()]),
        );
        test_decode_ok(
            pyobj!(t = (s = "Frog", l = [s = "Henry", l = [i = 1, i = 5]])),
            Animal::Frog("Henry".into(), vec![1, 5]),
        );
        test_decode_ok(
            pyobj!(t=(s="Cat", d={s="age" => i=5, s="name" => s="Molyneux"})),
            Animal::Cat {
                age: 5,
                name: "Molyneux".into(),
            },
        );
        test_decode_ok(
            pyobj!(l=[t=(s="Dog"), t=(s="Dog"),
                                 t=(s="Cat", d={s="age" => i=5, s="name" => s="?"})]),
            vec![
                Animal::Dog,
                Animal::Dog,
                Animal::Cat {
                    age: 5,
                    name: "?".into(),
                },
            ],
        );

        // string/dict representation
        test_decode_ok(pyobj!(s = "Dog"), Animal::Dog);
        test_decode_ok(
            pyobj!(d={s="AntHive" => l=[s="ant", s="aunt"]}),
            Animal::AntHive(vec!["ant".into(), "aunt".into()]),
        );
        test_decode_ok(
            pyobj!(d={s="Frog" => l=[s="Henry", l=[i=1, i=5]]}),
            Animal::Frog("Henry".into(), vec![1, 5]),
        );
        test_decode_ok(
            pyobj!(d={s="Cat" => d={s="age" => i=5, s="name" => s="Molyneux"}}),
            Animal::Cat {
                age: 5,
                name: "Molyneux".into(),
            },
        );
        test_decode_ok(
            pyobj!(l=[s="Dog", s="Dog",
                                 d={s="Cat" => d={s="age" => i=5, s="name" => s="?"}}]),
            vec![
                Animal::Dog,
                Animal::Dog,
                Animal::Cat {
                    age: 5,
                    name: "?".into(),
                },
            ],
        );
    }
}

mod value_tests {
    use crate::DeOptions;
    use crate::Deserializer;
    use crate::HashableValue;
    use crate::SerOptions;
    use crate::Value;
    use crate::error::Error;
    use crate::error::ErrorCode;
    use crate::from_slice;
    use crate::object::DictObject;
    use crate::object::PickleObject;
    use crate::to_vec;
    use crate::value_from_reader;
    use crate::value_from_slice;
    use crate::value_to_vec;
    use num_bigint::BigInt;
    use quickcheck::Gen;
    use quickcheck::QuickCheck;
    use rand::Rng;
    use rand::rng;
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::iter::FromIterator;

    // combinations of (python major, pickle proto) to test
    const TEST_CASES: &[(u32, u32)] = &[
        (2, 0),
        (2, 1),
        (2, 2),
        (3, 0),
        (3, 1),
        (3, 2),
        (3, 3),
        (3, 4),
        (3, 5),
    ];

    fn get_test_object(pyver: u32, proto: u32) -> Value {
        // Reproduces the test_object from test/data/generate.py.
        let longish = BigInt::from(10000000000u64) * BigInt::from(10000000000u64);
        let mut obj = pyobj!(d={
            n=None           => n=None,
            b=False          => t=(b=False, b=True),
            i=10             => i=100000,
            ii=longish       => ii=longish,
            f=1.0            => f=1.0,
            bb=b"bytes"      => bb=b"bytes",
            s="string"       => s="string",
            fs=(i=0, i=42)   => fs=(i=0, i=42),
            t=(i=1, i=2)     => t=(i=1, i=2, i=3),
            t=()             => l=[
                l=[i=1, i=2, i=3],
                ss=(i=0, i=42),
                d={},
                bb=b"\x00\x55\xaa\xff"
            ]
        });
        // For protocols that use NEWOBJ (proto >= 2), class instances are
        // deserialized as Objects. For older protocols that use
        // _reconstructor via REDUCE, BUILD replaces the standin with the
        // state dict directly.
        let uses_newobj = proto >= 2;
        match &mut obj {
            Value::Dict(map) => {
                let mut map = map.inner_mut();
                if uses_newobj {
                    let mut class_obj = DictObject::new("__main__".into(), "Class".into());
                    if pyver == 2 {
                        class_obj.__setstate__(pyobj!(d={bb=b"attr" => i=5})).unwrap();
                    } else {
                        class_obj.__setstate__(pyobj!(d={s="attr" => i=5})).unwrap();
                    }
                    map.insert(
                        hpyobj!(i = 7),
                        Value::Object(crate::value::Shared::new(Box::new(class_obj))),
                    );
                } else {
                    // _reconstructor path: BUILD replaces standin with state dict
                    if pyver == 2 {
                        map.insert(hpyobj!(i = 7), pyobj!(d={bb=b"attr" => i=5}));
                    } else {
                        map.insert(hpyobj!(i = 7), pyobj!(d={s="attr" => i=5}));
                    }
                }
            }
            _ => unreachable!(),
        }
        obj
    }

    #[test]
    fn unpickle_all() {
        for &(major, proto) in TEST_CASES {
            let file =
                File::open(format!("test/data/tests_py{}_proto{}.pickle", major, proto)).unwrap();
            let comparison = get_test_object(major, proto);
            let unpickled = value_from_reader(file, Default::default()).unwrap();
            assert_eq!(unpickled, comparison, "py {}, proto {}", major, proto);
        }
    }

    #[test]
    fn roundtrip() {
        // Use proto 0 (no NEWOBJ) so the test object has no Object variants.
        let dict = get_test_object(2, 0);
        let vec: Vec<_> = value_to_vec(&dict, Default::default()).unwrap();
        let tripped = value_from_slice(&vec, Default::default()).unwrap();
        assert_eq!(dict, tripped);
    }

    // The test pickles encode a recursive structure shaped as
    // `List[ Tuple([ List([ <back-edge> ]) ]) ]`. The back-edge lives in the
    // innermost (mutable) list. `f` inspects that slot. Default options now make
    // it a `Value::Weak` (navigable, leak-free) rather than the old
    // `Err(Recursive)`.
    fn with_back_edge(value: Value, f: impl FnOnce(&Value)) {
        let outer = value.list_ref().expect("outer list");
        let outer_i = outer.inner();
        let tup = outer_i[0].tuple_ref().expect("tuple");
        let tup_i = tup.inner();
        let inner = tup_i[0].list_ref().expect("inner list");
        let inner_i = inner.inner();
        assert_eq!(inner_i.len(), 1, "inner list holds one back-edge");
        f(&inner_i[0]);
    }

    #[test]
    fn recursive() {
        for proto in &[0, 1, 2, 3, 4, 5] {
            let file =
                File::open(format!("test/data/test_recursive_proto{}.pickle", proto)).unwrap();
            let value = value_from_reader(file, Default::default())
                .unwrap_or_else(|e| panic!("proto {proto}: {e:?}"));
            with_back_edge(value, |slot| match slot {
                Value::Weak(w) => {
                    assert!(
                        w.upgrade().is_some(),
                        "weak back-edge should still be alive"
                    );
                }
                other => panic!("expected weak back-edge, got {other:?}"),
            });
        }
    }

    #[test]
    fn recursive_with_replace() {
        // With `replace_recursive_structures`, the back-edge becomes `None`.
        for proto in &[0, 1, 2, 3, 4, 5] {
            let file =
                File::open(format!("test/data/test_recursive_proto{}.pickle", proto)).unwrap();
            let value = value_from_reader(file, DeOptions::new().replace_recursive_structures())
                .unwrap_or_else(|e| panic!("proto {proto}: {e:?}"));
            with_back_edge(value, |slot| {
                assert_eq!(*slot, Value::None, "back-edge should be replaced by None");
            });
        }
    }

    #[test]
    fn weak_cycle_upgrades_to_a_live_list() {
        let data = std::fs::read("test/data/test_recursive_proto2.pickle").unwrap();
        let value = value_from_slice(&data, Default::default()).unwrap();
        with_back_edge(value, |slot| match slot {
            Value::Weak(w) => {
                let upgraded = w.upgrade().expect("weak still alive");
                assert!(
                    matches!(upgraded, Value::List(_)),
                    "weak back-edge upgrades to the recursive list"
                );
            }
            other => panic!("expected weak back-edge, got {other:?}"),
        });
    }

    #[test]
    fn recursive_value_serializes_without_overflow() {
        // A recursive structure parses to a Weak back-edge by default; serializing
        // it must NOT follow the back-edge (which would recurse forever / abort).
        let data = std::fs::read("test/data/test_recursive_proto2.pickle").unwrap();
        let value = value_from_slice(&data, Default::default()).unwrap();
        let bytes = value_to_vec(&value, Default::default()).expect("pickle serialize");
        assert!(!bytes.is_empty());
        // serde path too (used by serde_json etc).
        let _ = format!("{value}");
    }

    #[test]
    fn recursive_serde_decode_stops_at_back_edge() {
        // Typed decoding of `[([<back-edge>],)]` must not follow the back-edge.
        for proto in &[0, 1, 2, 3, 4, 5] {
            let data = std::fs::read(format!("test/data/test_recursive_proto{proto}.pickle")).unwrap();
            let value: serde_json::Value = from_slice(&data, Default::default())
                .unwrap_or_else(|e| panic!("proto {proto}: {e:?}"));
            assert_eq!(value, serde_json::json!([[[null]]]), "proto {proto}");
        }
    }

    #[test]
    fn stream_state_does_not_carry_between_pickles() {
        // An unresolved global, then the tuple (1, 2) twice, on one stream.
        let global = b"\x80\x02cmymod\nMyClass\n.";
        let tuple = b"\x80\x02K\x01K\x02\x86.";
        let stream = [&global[..], tuple, tuple].concat();
        let mut de = Deserializer::new(stream.as_slice(), DeOptions::new());
        assert!(de.deserialize_value().is_err());
        de.reset_memo();
        let first = de.deserialize_value().expect("error must not leak into the next pickle");
        de.reset_memo();
        let second = de.deserialize_value().unwrap();
        de.end().unwrap();
        assert_eq!(first, second);
        let first = first.tuple_ref().expect("tuple");
        assert_eq!(
            std::rc::Rc::strong_count(first.rc_ref()),
            1,
            "reset_memo must release cached values of earlier pickles"
        );
    }

    #[test]
    fn huge_memo_id_does_not_allocate_up_to_it() {
        // NONE, LONG_BINPUT 0x7fffffff, STOP. Growing a dense memo to that id
        // needs tens of GiB; the entry must be stored without doing so.
        let data = b"N\x72\xff\xff\xff\x7f.";
        assert_eq!(value_from_slice(data, Default::default()).unwrap(), Value::None);
    }

    #[test]
    fn far_memo_ids_round_trip_through_get() {
        // (1 LONG_BINPUT 0x7fffffff, 2 BINPUT 3, LONG_BINGET 0x7fffffff, BINGET 3)
        // tuple: both the far and the near id resolve.
        let data = b"(K\x01r\xff\xff\xff\x7fK\x02q\x03j\xff\xff\xff\x7fh\x03t.";
        let expected = Value::Tuple(vec![Value::I64(1), Value::I64(2), Value::I64(1), Value::I64(2)].into());
        assert_eq!(value_from_slice(data, Default::default()).unwrap(), expected);
    }

    #[test]
    fn stepped_memo_ids_do_not_grow_the_memo_to_them() {
        // Each LONG_BINPUT names an id just past the previous one plus the
        // dense slack; ids must not drag the dense memo along with them.
        let mut data = vec![b'N'];
        let mut id: u32 = 0;
        for _ in 0..140_000 {
            id += 4097;
            data.push(b'r');
            data.extend_from_slice(&id.to_le_bytes());
        }
        data.push(b'.');
        assert_eq!(value_from_slice(&data, Default::default()).unwrap(), Value::None);
    }

    #[test]
    fn memoize_counts_far_entries() {
        // MARK, None LONG_BINPUT 5000, 1 MEMOIZE (id 1, since one entry
        // exists), BINGET 1, LONG_BINGET 5000, TUPLE.
        let data = b"(Nr\x88\x13\x00\x00K\x01\x94h\x01j\x88\x13\x00\x00t.";
        let expected = Value::Tuple(vec![Value::None, Value::I64(1), Value::I64(1), Value::None].into());
        assert_eq!(value_from_slice(data, Default::default()).unwrap(), expected);
    }

    #[test]
    fn nested_unresolved_global_errors_by_default() {
        // `((unresolved_global,),)` -- a global nested two tuples deep. The old
        // converter errored on an unresolved global at any depth; the single-pass
        // parser must too (not silently map it to None).
        let data = b"\x80\x02cmymod\nMyClass\n\x85\x85.";
        assert!(
            value_from_slice(data, Default::default()).is_err(),
            "nested unresolved global must error by default"
        );
        // With the replace option it is allowed (becomes None).
        assert!(
            value_from_slice(data, DeOptions::new().replace_unresolved_globals()).is_ok(),
            "replace_unresolved_globals should permit it"
        );
        assert!(
            from_slice::<serde_json::Value>(data, Default::default()).is_err(),
            "typed decoding must error on it too"
        );
    }

    #[test]
    fn object_self_cycle_does_not_crash() {
        // An object whose state refers back to itself (`n.self_ref = n`). The
        // cycle-breaker must turn the back-edge into a Weak inside object state,
        // so Display/serialize do not recurse forever.
        let data = std::fs::read("test/data/test_object_cycle_proto2.pickle").unwrap();
        let value = value_from_slice(&data, Default::default()).unwrap();
        let _ = format!("{value}");
        let _ = value_to_vec(&value, Default::default()).expect("pickle serialize");
    }

    #[test]
    fn fuzzing() {
        // Tries to ensure that we don't panic when encountering strange streams.
        for _ in 0..1000 {
            let mut stream = [0u8; 1000];
            rng().fill_bytes(&mut stream);
            if *stream.last().unwrap() == b'.' {
                continue;
            }
            // These must all fail with an error, since we skip the check if the
            // last byte is a STOP opcode.
            assert!(value_from_slice(&stream, Default::default()).is_err());
        }
    }

    #[test]
    fn qc_roundtrip() {
        fn roundtrip(original: Value) -> quickcheck::TestResult {
            // NaN != NaN per IEEE 754 / Python semantics, so values
            // containing NaN can never compare equal after roundtrip.
            if original.contains_nan() {
                return quickcheck::TestResult::discard();
            }
            let vec: Vec<_> = value_to_vec(&original, Default::default()).unwrap();
            let tripped = value_from_slice(&vec, Default::default()).unwrap();
            quickcheck::TestResult::from_bool(original == tripped)
        }
        QuickCheck::new()
            .rng(Gen::new(10))
            .tests(5000)
            .quickcheck(roundtrip as fn(_) -> quickcheck::TestResult);
    }

    #[test]
    fn roundtrip_json() {
        let original: serde_json::Value = serde_json::from_str(
            r#"[
            {"null": null,
             "false": false,
             "true": true,
             "int": -1238571,
             "float": 1.5e10,
             "list": [false, 5, "true", 3.8]
            }
        ]"#,
        )
        .unwrap();
        let vec: Vec<_> = to_vec(&original, Default::default()).unwrap();
        let tripped: serde_json::Value = from_slice(&vec, Default::default()).unwrap();
        assert_eq!(original, tripped);
    }

    #[test]
    fn bytestring_v2_py3_roundtrip() {
        let original = Value::Bytes(b"123\xff\xfe".to_vec().into());
        let vec: Vec<_> = value_to_vec(&original, SerOptions::new().proto_v2()).unwrap();
        let opts = DeOptions::new().decode_utf8();
        let mut de = Deserializer::new(vec.as_slice(), opts);
        let tripped: Value = de.deserialize_value().unwrap();
        assert_eq!(original, tripped);
        de.end().unwrap();
    }

    #[test]
    fn no_decode_keeps_bytes() {
        let latin1 = b"Gro\xdfer Kurf\xfcrst";
        let mut pickle = vec![0x80, 0x02];
        pickle.push(b'U');
        pickle.push(latin1.len() as u8);
        pickle.extend_from_slice(latin1);
        pickle.push(b'.');

        let val = value_from_slice(&pickle, DeOptions::new()).unwrap();
        assert_eq!(val, Value::Bytes(latin1.to_vec().into()));
    }

    #[test]
    fn utf8_only_falls_back_to_bytes() {
        let latin1 = b"Gro\xdfer Kurf\xfcrst";
        let mut pickle = vec![0x80, 0x02];
        pickle.push(b'U');
        pickle.push(latin1.len() as u8);
        pickle.extend_from_slice(latin1);
        pickle.push(b'.');

        let opts = DeOptions::new().decode_utf8();
        let val = value_from_slice(&pickle, opts).unwrap();
        assert_eq!(val, Value::Bytes(latin1.to_vec().into()));
    }

    #[test]
    fn decode_strings_decodes_latin1() {
        // decode_strings() = utf8 + latin1, so non-UTF-8 input that would
        // otherwise stay as Bytes is promoted to String via the latin1 path.
        let latin1 = b"Gro\xdfer Kurf\xfcrst";
        let mut pickle = vec![0x80, 0x02];
        pickle.push(b'U');
        pickle.push(latin1.len() as u8);
        pickle.extend_from_slice(latin1);
        pickle.push(b'.');

        let val = value_from_slice(&pickle, DeOptions::new().decode_strings()).unwrap();
        let s = val.string_ref().expect("expected String, not Bytes");
        assert_eq!(s.inner().as_str(), "Großer Kurfürst");
    }

    #[test]
    fn decode_strings_prefers_utf8() {
        // With both decoders enabled, valid UTF-8 must take the utf8 path,
        // not latin1 -- otherwise high-byte sequences would silently mojibake.
        let utf8 = b"hello world";
        let mut pickle = vec![0x80, 0x02];
        pickle.push(b'U');
        pickle.push(utf8.len() as u8);
        pickle.extend_from_slice(utf8);
        pickle.push(b'.');

        let val = value_from_slice(&pickle, DeOptions::new().decode_strings()).unwrap();
        assert_eq!(val, Value::String("hello world".to_string().into()));
    }

    #[test]
    fn latin1_decoding_grosser_kurfurst() {
        // "Großer Kurfürst" in latin-1: ß = 0xDF, ü = 0xFC
        let latin1 = b"Gro\xdfer Kurf\xfcrst";
        let mut pickle = vec![0x80, 0x02];
        pickle.push(b'U'); // ShortBinString
        pickle.push(latin1.len() as u8);
        pickle.extend_from_slice(latin1);
        pickle.push(b'.');

        let opts = DeOptions::new().decode_latin1();
        let val = value_from_slice(&pickle, opts).unwrap();
        assert_eq!(
            val,
            Value::String("Gro\u{00df}er Kurf\u{00fc}rst".to_string().into())
        );
        let s = val.string_ref().expect("expected String");
        assert_eq!(s.inner().as_str(), "Großer Kurfürst");
    }

    #[test]
    fn latin1_decoding_all_high_bytes() {
        let all_bytes: Vec<u8> = (0u8..=255).collect();
        let mut pickle = vec![0x80, 0x02];
        pickle.push(b'T'); // BinString (i32 length prefix)
        pickle.extend_from_slice(&(all_bytes.len() as i32).to_le_bytes());
        pickle.extend_from_slice(&all_bytes);
        pickle.push(b'.');

        let opts = DeOptions::new().decode_latin1();
        let val = value_from_slice(&pickle, opts).unwrap();
        let s = val.string_ref().expect("expected String");
        assert_eq!(s.inner().chars().count(), 256);
        // Latin-1 -> Unicode is the identity map on codepoints 0x00..=0xFF.
        for (i, ch) in s.inner().chars().enumerate() {
            assert_eq!(ch as u32, i as u32, "byte {i:#04x}");
        }
    }

    #[test]
    fn binunicode_rejects_invalid_utf8() {
        // BINUNICODE carries UTF-8 data from Python str objects, so
        // invalid UTF-8 here is a broken pickle regardless of decode opts.
        let bad = b"\xdf\xfc";
        let mut pickle = vec![0x80, 0x02];
        pickle.push(b'X'); // BinUnicode
        pickle.extend_from_slice(&(bad.len() as u32).to_le_bytes());
        pickle.extend_from_slice(bad);
        pickle.push(b'.');

        assert!(value_from_slice(&pickle, DeOptions::new()).is_err());
        assert!(value_from_slice(&pickle, DeOptions::new().decode_strings()).is_err());
    }

    #[test]
    fn unresolvable_global() {
        let data = std::fs::read("test/data/test_unresolvable_global.pickle").unwrap();
        assert!(value_from_slice(&data, Default::default()).is_err());
        let val = value_from_slice(&data, DeOptions::new().replace_unresolved_globals()).unwrap();
        assert_eq!(val, Value::None);
        let serde_val: serde_json::Value =
            from_slice(&data, DeOptions::new().replace_unresolved_globals()).unwrap();
        assert_eq!(serde_val, serde_json::Value::Null);
    }

    #[test]
    fn simple_class_as_dict_object() {
        for proto in 2..=5 {
            let data =
                std::fs::read(format!("test/data/test_simple_class_proto{proto}.pickle")).unwrap();
            let val = value_from_slice(&data, Default::default()).unwrap();
            let obj = val
                .object_ref()
                .unwrap_or_else(|| panic!("proto {proto}: expected Object, got {val:?}"));
            let obj = obj.inner();
            let (module, class) = obj.class_info();
            assert_eq!(module, "__main__");
            assert_eq!(class, "SimpleClass");

            let dict_obj = obj
                .as_any()
                .downcast_ref::<DictObject>()
                .expect("expected DictObject");
            let state = dict_obj.state();
            assert_eq!(
                state.get(&hpyobj!(s = "x")),
                Some(&pyobj!(i = 42)),
                "proto {proto}"
            );
            assert_eq!(
                state.get(&hpyobj!(s = "name")),
                Some(&pyobj!(s = "hello")),
                "proto {proto}"
            );
        }

        // Proto < 2 needs replace_reconstructor to produce Objects.
        for proto in 0..2 {
            let data =
                std::fs::read(format!("test/data/test_simple_class_proto{proto}.pickle")).unwrap();
            let opts = DeOptions::new().replace_reconstructor_objects_structures();
            let val = value_from_slice(&data, opts).unwrap();
            let obj = val.object_ref().unwrap_or_else(|| {
                panic!("proto {proto} with replace_reconstructor: expected Object, got {val:?}")
            });
            let obj = obj.inner();
            let dict_obj = obj
                .as_any()
                .downcast_ref::<DictObject>()
                .expect("expected DictObject");
            let state = dict_obj.state();
            assert_eq!(
                state.get(&hpyobj!(s = "x")),
                Some(&pyobj!(i = 42)),
                "proto {proto}"
            );
        }
    }

    #[test]
    fn slotted_class_as_dict_object() {
        for proto in 2..=5 {
            let data =
                std::fs::read(format!("test/data/test_slotted_class_proto{proto}.pickle")).unwrap();
            let val = value_from_slice(&data, Default::default()).unwrap();
            let obj = val.object_ref().expect("expected Object");
            let obj = obj.inner();
            let dict_obj = obj
                .as_any()
                .downcast_ref::<DictObject>()
                .expect("expected DictObject");
            let state = dict_obj.state();
            assert_eq!(
                state.get(&hpyobj!(s = "x")),
                Some(&pyobj!(i = 10)),
                "proto {proto}"
            );
            assert_eq!(
                state.get(&hpyobj!(s = "y")),
                Some(&pyobj!(i = 20)),
                "proto {proto}"
            );
        }
    }

    #[test]
    fn nested_class_as_dict_object() {
        for proto in 2..=5 {
            let data =
                std::fs::read(format!("test/data/test_nested_class_proto{proto}.pickle")).unwrap();
            let val = value_from_slice(&data, Default::default()).unwrap();
            let outer = val.object_ref().expect("expected Object");
            let outer = outer.inner();
            let outer_dict = outer
                .as_any()
                .downcast_ref::<DictObject>()
                .expect("expected DictObject");

            // "value" should be [1, 2, 3]
            let value_key = hpyobj!(s = "value");
            let list = outer_dict.state().get(&value_key).unwrap();
            assert_eq!(*list, pyobj!(l = [i = 1, i = 2, i = 3]), "proto {proto}");

            // "inner" should be another DictObject
            let inner_key = hpyobj!(s = "inner");
            let inner_val = outer_dict.state().get(&inner_key).unwrap();
            let inner_obj = inner_val.object_ref().expect("inner should be Object");
            let inner_obj = inner_obj.inner();
            let inner_dict = inner_obj
                .as_any()
                .downcast_ref::<DictObject>()
                .expect("inner should be DictObject");
            assert_eq!(
                inner_dict.state().get(&hpyobj!(s = "x")),
                Some(&pyobj!(i = 42)),
                "proto {proto}"
            );
        }
    }

    #[test]
    fn empty_class_as_dict_object() {
        for proto in 2..=5 {
            let data =
                std::fs::read(format!("test/data/test_empty_class_proto{proto}.pickle")).unwrap();
            let val = value_from_slice(&data, Default::default()).unwrap();
            let obj = val.object_ref().expect("expected Object");
            let obj = obj.inner();
            let dict_obj = obj
                .as_any()
                .downcast_ref::<DictObject>()
                .expect("expected DictObject");
            assert!(
                dict_obj.state().is_empty(),
                "proto {proto}: empty class should have empty state"
            );
        }
    }

    #[test]
    fn custom_object_factory() {
        use crate::object::ObjectConstructionInfo;
        use std::any::Any;

        #[derive(Clone, Debug)]
        struct CustomObj {
            module: String,
            class: String,
            state_value: Option<Value>,
        }

        impl std::fmt::Display for CustomObj {
            fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, "<custom {}.{}>", self.module, self.class)
            }
        }

        impl PickleObject for CustomObj {
            fn __setstate__(&mut self, state: Value) -> crate::Result<()> {
                self.state_value = Some(state);
                Ok(())
            }
            fn class_info(&self) -> (&str, &str) {
                (&self.module, &self.class)
            }
            fn __reduce__(&self) -> crate::object::ReduceResult {
                crate::object::ReduceResult {
                    module: self.module.clone(),
                    class: self.class.clone(),
                    args: Value::Tuple(crate::value::SharedFrozen::new(vec![])),
                    state: self.state_value.clone(),
                    list_items: None,
                    dict_items: None,
                }
            }
            fn eq_dyn(&self, other: &dyn PickleObject) -> bool {
                other.as_any().downcast_ref::<Self>().is_some_and(|o| {
                    self.module == o.module
                        && self.class == o.class
                        && self.state_value == o.state_value
                })
            }
            fn cmp_dyn(&self, other: &dyn PickleObject) -> std::cmp::Ordering {
                self.class_info().cmp(&other.class_info())
            }
            fn clone_dyn(&self) -> Box<dyn PickleObject> {
                Box::new(self.clone())
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }

        let factory: crate::ObjectFactory = std::rc::Rc::new(|info: ObjectConstructionInfo| {
            if info.class == "SimpleClass" {
                Some(Box::new(CustomObj {
                    module: info.module.to_owned(),
                    class: info.class.to_owned(),
                    state_value: None,
                }))
            } else {
                None // fall back to DictObject
            }
        });

        let data = std::fs::read("test/data/test_simple_class_proto4.pickle").unwrap();
        let val = value_from_slice(&data, DeOptions::new().object_factory(factory)).unwrap();
        let obj = val.object_ref().expect("expected Object");
        let obj = obj.inner();
        assert!(
            obj.as_any().downcast_ref::<CustomObj>().is_some(),
            "SimpleClass should be handled by custom factory"
        );
        let custom = obj.as_any().downcast_ref::<CustomObj>().unwrap();
        assert!(
            custom.state_value.is_some(),
            "__setstate__ should have been called"
        );

        // Factory only handles NestedClass; inner SimpleClass falls back to DictObject.
        let factory2: crate::ObjectFactory = std::rc::Rc::new(|info: ObjectConstructionInfo| {
            if info.class == "NestedClass" {
                Some(Box::new(CustomObj {
                    module: info.module.to_owned(),
                    class: info.class.to_owned(),
                    state_value: None,
                }))
            } else {
                None
            }
        });
        let data = std::fs::read("test/data/test_nested_class_proto4.pickle").unwrap();
        let val = value_from_slice(&data, DeOptions::new().object_factory(factory2)).unwrap();
        let obj = val.object_ref().expect("expected Object");
        let obj = obj.inner();
        let custom = obj.as_any().downcast_ref::<CustomObj>().unwrap();
        if let Some(state) = &custom.state_value {
            if let Value::Dict(d) = state {
                let d = d.inner();
                let inner = d.iter().find(|(k, _)| **k == hpyobj!(s = "inner"));
                if let Some((_, inner_val)) = inner {
                    assert!(
                        inner_val.object_ref().is_some(),
                        "inner SimpleClass should be a DictObject fallback"
                    );
                }
            }
        }
    }

    #[test]
    fn float_bigint_exact_comparison() {
        let two_53 = BigInt::from(1u64 << 53);
        let two_53_f = (1u64 << 53) as f64;

        // 2^53 is exactly representable as f64
        assert_eq!(
            HashableValue::Int(Box::new(two_53.clone())),
            HashableValue::F64(two_53_f)
        );

        // 2^53 + 1 loses precision in f64; the int is strictly greater
        let two_53_plus_1 = &two_53 + BigInt::from(1);
        assert_ne!(
            HashableValue::Int(Box::new(two_53_plus_1.clone())),
            HashableValue::F64(two_53_f)
        );
        assert!(HashableValue::Int(Box::new(two_53_plus_1)) > HashableValue::F64(two_53_f));

        let huge = BigInt::from(2).pow(100);
        assert!(HashableValue::Int(Box::new(huge.clone())) > HashableValue::F64(1.0e30));
        assert!(HashableValue::Int(Box::new(-huge)) < HashableValue::F64(-1.0e30));
    }

    #[test]
    fn neg_zero_equals_pos_zero() {
        assert_eq!(HashableValue::F64(-0.0), HashableValue::F64(0.0));
        assert_eq!(Value::F64(-0.0), Value::F64(0.0));
        assert_eq!(
            HashableValue::F64(-0.0).cmp(&HashableValue::F64(0.0)),
            std::cmp::Ordering::Equal
        );
    }

    #[test]
    fn nan_not_equal_to_self() {
        let nan = f64::NAN;
        assert_ne!(HashableValue::F64(nan), HashableValue::F64(nan));
        assert_ne!(Value::F64(nan), Value::F64(nan));
    }

    #[test]
    fn cross_type_numeric_equality() {
        assert_eq!(HashableValue::I64(1), HashableValue::F64(1.0));
        assert_eq!(HashableValue::Bool(true), HashableValue::I64(1));
        assert_eq!(HashableValue::Bool(true), HashableValue::F64(1.0));
        assert_eq!(HashableValue::I64(0), HashableValue::F64(0.0));
        assert_eq!(HashableValue::Bool(false), HashableValue::I64(0));
        assert_eq!(HashableValue::I64(256), HashableValue::F64(256.0));
        // Precision boundary: 2^53 + 1 is not exactly representable as f64
        assert_ne!(
            HashableValue::I64((1i64 << 53) + 1),
            HashableValue::F64((1u64 << 53) as f64)
        );
    }

    #[test]
    fn unpickle_numeric_edges() {
        let data = std::fs::read("test/data/test_numeric_edges.pickle").unwrap();
        let val = value_from_slice(&data, Default::default()).unwrap();
        let dict = val.dict_ref().expect("expected dict");
        let dict = dict.inner();

        let key = hpyobj!(s = "neg_zero");
        let entry = dict.get(&key).unwrap();
        if let Value::Tuple(t) = entry {
            let inner = t.inner();
            assert_eq!(inner[0], inner[1], "-0.0 should equal 0.0");
        }

        // I64 and F64 are distinct Value types but equal as HashableValue
        let key = hpyobj!(s = "int_one_float_one");
        let entry = dict.get(&key).unwrap();
        if let Value::Tuple(t) = entry {
            let inner = t.inner();
            let a = inner[0].clone().into_hashable().unwrap();
            let b = inner[1].clone().into_hashable().unwrap();
            assert_eq!(a, b, "1 should equal 1.0 as HashableValue");
        }
    }

    #[test]
    fn unpickle_nan_and_zeros() {
        let data = std::fs::read("test/data/test_nan_and_zeros.pickle").unwrap();
        let val = value_from_slice(&data, Default::default()).unwrap();
        let dict = val.dict_ref().expect("expected dict");
        let dict = dict.inner();

        let key = hpyobj!(s = "nan_in_list");
        let list = dict.get(&key).unwrap().list_ref().unwrap();
        let list = list.inner();
        assert_eq!(list.len(), 3);
        assert!(matches!(list[0], Value::F64(f) if f.is_nan()));

        // Python deduplicates -0.0/0.0 and 1/1.0 in sets
        let key = hpyobj!(s = "neg_zero_in_set");
        let set = dict.get(&key).unwrap().set_ref().unwrap();
        assert_eq!(set.inner().len(), 1);

        let key = hpyobj!(s = "int_float_in_set");
        let set = dict.get(&key).unwrap().set_ref().unwrap();
        assert_eq!(set.inner().len(), 1);
    }

    #[test]
    fn unpickle_set_dedup() {
        // Python: {1, 1.0, True} -> {1}
        let data = std::fs::read("test/data/test_set_dedup.pickle").unwrap();
        let val = value_from_slice(&data, Default::default()).unwrap();
        assert_eq!(val.set_ref().unwrap().inner().len(), 1);
    }

    #[test]
    fn unpickle_dict_numeric_keys() {
        // Python: d[1]="int"; d[1.0]="float"; d[True]="bool" -> {1: "bool"}
        let data = std::fs::read("test/data/test_dict_numeric_keys.pickle").unwrap();
        let val = value_from_slice(&data, Default::default()).unwrap();
        assert_eq!(val.dict_ref().unwrap().inner().len(), 1);
    }

    #[test]
    fn bigint_normalized_to_i64() {
        // BigInts that fit in i64 should be deserialized as I64, including
        // inside object state (de_value_to_public_value path).
        for proto in 2..=5 {
            let data = std::fs::read(format!(
                "test/data/test_bigint_normalization_proto{proto}.pickle"
            ))
            .unwrap();
            let val = value_from_slice(&data, Default::default()).unwrap();
            let obj = val.object_ref().expect("expected Object");
            let obj = obj.inner();
            let dict_obj = obj
                .as_any()
                .downcast_ref::<DictObject>()
                .expect("expected DictObject");
            let state = dict_obj.state();

            assert_eq!(
                state.get(&hpyobj!(s = "small")),
                Some(&pyobj!(i = 42)),
                "proto {proto}: small int"
            );
            // 2^62 fits in i64, should be normalized from Int to I64
            assert!(
                matches!(state.get(&hpyobj!(s = "fits_i64")), Some(Value::I64(_))),
                "proto {proto}: 2^62 should be I64"
            );
            // 2^100 does not fit, should stay as Int
            assert!(
                matches!(state.get(&hpyobj!(s = "big")), Some(Value::Int(_))),
                "proto {proto}: 2^100 should be Int"
            );
        }
    }

    #[test]
    fn shared_refs_are_deduplicated() {
        // Python shares memo'd objects by reference. When the same list, dict,
        // or string appears multiple times in a pickle, deserialization should
        // produce Shared/SharedFrozen values backed by the same Rc.
        for proto in 0..=5 {
            let data =
                std::fs::read(format!("test/data/test_shared_refs_proto{proto}.pickle")).unwrap();
            let val = value_from_slice(&data, Default::default()).unwrap();
            let dict = val.dict_ref().expect("expected dict");
            let dict = dict.inner();

            let a = dict.get(&hpyobj!(s = "a")).unwrap().list_ref().unwrap();
            let b = dict.get(&hpyobj!(s = "b")).unwrap().list_ref().unwrap();
            assert!(a.ptr_eq(b), "proto {proto}: lists should share identity");

            let c = dict.get(&hpyobj!(s = "c")).unwrap().dict_ref().unwrap();
            let d = dict.get(&hpyobj!(s = "d")).unwrap().dict_ref().unwrap();
            assert!(c.ptr_eq(d), "proto {proto}: dicts should share identity");

            let e = dict.get(&hpyobj!(s = "e")).unwrap().string_ref().unwrap();
            let f = dict.get(&hpyobj!(s = "f")).unwrap().string_ref().unwrap();
            assert!(e.ptr_eq(f), "proto {proto}: strings should share identity");
        }
    }

    #[test]
    fn shared_refs_in_object_state() {
        // Objects whose __dict__ references the same list/dict should share
        // them after deserialization (de_value_to_public_value path).
        for proto in 2..=5 {
            let data = std::fs::read(format!(
                "test/data/test_shared_object_state_proto{proto}.pickle"
            ))
            .unwrap();
            let val = value_from_slice(&data, Default::default()).unwrap();
            let outer = val.dict_ref().expect("expected dict");
            let outer = outer.inner();

            let obj_a = outer.get(&hpyobj!(s = "a")).unwrap().object_ref().unwrap();
            let obj_a = obj_a.inner();
            let obj_b = outer.get(&hpyobj!(s = "b")).unwrap().object_ref().unwrap();
            let obj_b = obj_b.inner();
            let a_state = obj_a.as_any().downcast_ref::<DictObject>().unwrap().state();
            let b_state = obj_b.as_any().downcast_ref::<DictObject>().unwrap().state();

            let a_data = a_state
                .get(&hpyobj!(s = "data"))
                .unwrap()
                .list_ref()
                .unwrap();
            let b_data = b_state
                .get(&hpyobj!(s = "data"))
                .unwrap()
                .list_ref()
                .unwrap();
            assert!(
                a_data.ptr_eq(b_data),
                "proto {proto}: object state lists should share identity"
            );

            let a_meta = a_state
                .get(&hpyobj!(s = "meta"))
                .unwrap()
                .dict_ref()
                .unwrap();
            let b_meta = b_state
                .get(&hpyobj!(s = "meta"))
                .unwrap()
                .dict_ref()
                .unwrap();
            assert!(
                a_meta.ptr_eq(b_meta),
                "proto {proto}: object state dicts should share identity"
            );

            // The raw_list at the top level should share identity with the objects' lists
            let raw_list = outer
                .get(&hpyobj!(s = "raw_list"))
                .unwrap()
                .list_ref()
                .unwrap();
            assert!(
                raw_list.ptr_eq(a_data),
                "proto {proto}: raw list and object state list should share identity"
            );
        }
    }

    #[test]
    fn unhashable_keys_error_by_default() {
        let cases: [&[u8]; 4] = [
            // {[]: 1} via SETITEMS
            b"\x80\x02}(]K\x01u.",
            // {[]: 1} via DICT
            b"\x80\x02(]K\x01d.",
            // frozenset([[]]) via FROZENSET
            b"\x80\x04(]\x91.",
            // {[]} via ADDITEMS
            b"\x80\x04\x8f(]\x90.",
        ];
        for data in cases {
            match value_from_slice(data, DeOptions::new()) {
                Err(Error::Eval(ErrorCode::ValueNotHashable, _)) => {}
                other => panic!("{data:?}: expected ValueNotHashable, got {other:?}"),
            }
        }
    }

    #[test]
    fn unhashable_keys_dropped_and_recorded() {
        // {[]: 1} followed by a second pickle of 1.
        let data = b"\x80\x02}(]K\x01u.\x80\x02K\x01.";
        let mut de = Deserializer::new(&data[..], DeOptions::new().drop_unhashable_keys());

        let value = de.deserialize_value().unwrap();
        let dict = value.dict_ref().expect("expected dict");
        assert!(dict.inner().is_empty());
        let [dropped] = de.dropped_entries() else {
            panic!("expected one dropped entry: {:?}", de.dropped_entries());
        };
        assert_eq!(dropped.key, pyobj!(l = []));
        assert_eq!(dropped.value, Some(pyobj!(i = 1)));
        let container = dropped.container.dict_ref().expect("expected dict container");
        assert!(container.ptr_eq(dict));

        assert_eq!(de.deserialize_value().unwrap(), pyobj!(i = 1));
        assert!(de.dropped_entries().is_empty());
    }

    #[test]
    fn unhashable_set_items_dropped_and_recorded() {
        let data = b"\x80\x04\x8f(]K\x01\x90.";
        let mut de = Deserializer::new(&data[..], DeOptions::new().drop_unhashable_keys());

        let value = de.deserialize_value().unwrap();
        assert_eq!(value, pyobj!(ss = (i = 1)));
        let [dropped] = de.dropped_entries() else {
            panic!("expected one dropped entry: {:?}", de.dropped_entries());
        };
        assert_eq!(dropped.key, pyobj!(l = []));
        assert_eq!(dropped.value, None);
        assert_eq!(dropped.container, value);
    }

    #[test]
    fn python3_copyreg_matches_copy_reg() {
        let py3: &[u8] = b"ccopyreg\n_reconstructor\np0\n(c__main__\nC\np1\ncbuiltins\nobject\np2\nNtp3\nRp4\n(dp5\nVx\np6\nI1\nsb.";
        let py2 = [b"ccopy_reg".as_slice(), &py3[b"ccopyreg".len()..]].concat();
        let options = [
            DeOptions::new(),
            DeOptions::new().replace_reconstructor_objects_structures(),
        ];
        for opts in options {
            let a = value_from_slice(py3, opts.clone());
            let b = value_from_slice(&py2, opts.clone());
            match (a, b) {
                (Ok(a), Ok(b)) => assert_eq!(a, b, "{opts:?}"),
                (Err(Error::Eval(a, _)), Err(Error::Eval(b, _)))
                | (Err(Error::Syntax(a)), Err(Error::Syntax(b))) => assert_eq!(a, b, "{opts:?}"),
                (a, b) => panic!("{opts:?}: {a:?} != {b:?}"),
            }
        }

        let replaced = DeOptions::new().replace_reconstructor_objects_structures();
        let value = value_from_slice(py3, replaced).unwrap();
        assert!(value.object_ref().is_some(), "{value:?}");
    }

    #[test]
    fn non_dict_tuple_state_kept_whole() {
        let mut obj = DictObject::new("m".into(), "C".into());
        let state = Value::Tuple(vec![Value::I64(1), Value::I64(2)].into());
        obj.__setstate__(state.clone()).unwrap();
        assert_eq!(obj.state().get(&hpyobj!(s = "__state__")), Some(&state));

        let mut obj = DictObject::new("m".into(), "C".into());
        obj.__setstate__(pyobj!(t = (d = {s = "a" => i = 1}, d = {s = "b" => i = 2}))).unwrap();
        assert_eq!(obj.state().get(&hpyobj!(s = "a")), Some(&pyobj!(i = 1)));
        assert_eq!(obj.state().get(&hpyobj!(s = "b")), Some(&pyobj!(i = 2)));
        assert_eq!(obj.state().get(&hpyobj!(s = "__state__")), None);
    }

    #[test]
    fn serde_bigint_beyond_i128_errors() {
        let value = Value::Int(Box::new(BigInt::from(1) << 200));
        assert!(serde_json::to_string(&value).is_err());
    }

    #[test]
    fn serde_dict_keys_not_dropped() {
        let value = pyobj!(d = {t = (i = 1, i = 2) => i = 3});
        let bytes = to_vec(&value, SerOptions::new()).unwrap();
        assert_eq!(value_from_slice(&bytes, DeOptions::new()).unwrap(), value);

        let value = pyobj!(d = {i = 1 => s = "a"});
        assert_eq!(serde_json::to_string(&value).unwrap(), r#"{"1":"a"}"#);
    }

    #[test]
    fn display_shows_string_and_bytes_contents() {
        let value = pyobj!(l = [s = "a", bb = b"b"]);
        assert_eq!(value.to_string(), r#"["a", b[98]]"#);
    }

    #[test]
    fn serde_frozenset_key_stays_hashable() {
        // serde has no set type, so a frozenset key comes back as a tuple.
        let value = pyobj!(d = {fs = (i = 1) => i = 2});
        let bytes = to_vec(&value, SerOptions::new()).unwrap();
        let decoded = value_from_slice(&bytes, DeOptions::new()).unwrap();
        assert_eq!(decoded, pyobj!(d = {t = (i = 1) => i = 2}));
    }

    #[test]
    fn object_setitem_receives_original_key() {
        use crate::object::ObjectConstructionInfo;
        use std::any::Any;

        #[derive(Clone, Debug, Default)]
        struct KeyRecorder {
            keys: Vec<Value>,
        }

        impl std::fmt::Display for KeyRecorder {
            fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, "<KeyRecorder>")
            }
        }

        impl PickleObject for KeyRecorder {
            fn __setitem__(&mut self, key: Value, _value: Value) -> crate::Result<()> {
                self.keys.push(key);
                Ok(())
            }
            fn class_info(&self) -> (&str, &str) {
                ("__main__", "C")
            }
            fn __reduce__(&self) -> crate::object::ReduceResult {
                crate::object::ReduceResult {
                    module: "__main__".into(),
                    class: "C".into(),
                    args: Value::Tuple(vec![].into()),
                    state: None,
                    list_items: None,
                    dict_items: None,
                }
            }
            fn eq_dyn(&self, other: &dyn PickleObject) -> bool {
                other.as_any().downcast_ref::<Self>().is_some_and(|o| self.keys == o.keys)
            }
            fn cmp_dyn(&self, other: &dyn PickleObject) -> std::cmp::Ordering {
                self.class_info().cmp(&other.class_info())
            }
            fn clone_dyn(&self) -> Box<dyn PickleObject> {
                Box::new(self.clone())
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }

        let factory: crate::ObjectFactory = std::rc::Rc::new(|info: ObjectConstructionInfo| {
            (info.class == "C").then(|| Box::new(KeyRecorder::default()) as Box<dyn PickleObject>)
        });
        // C() then SETITEMS with a K() instance (a DictObject) as the key.
        let data = b"\x80\x02c__main__\nC\n)\x81(c__main__\nK\n)\x81K\x01u.";
        let value = value_from_slice(data, DeOptions::new().object_factory(factory)).unwrap();
        let object = value.object_ref().expect("object");
        let object = object.inner();
        let recorder = object.as_any().downcast_ref::<KeyRecorder>().expect("KeyRecorder");
        assert_eq!(recorder.keys.len(), 1);
        let key = recorder.keys[0].object_ref().expect("the key keeps its object form");
        assert_eq!(key.inner().class_info(), ("__main__", "K"));
    }

    #[test]
    fn dict_object_used_as_its_own_key() {
        // c = C(); c[c] = 1
        let data = b"\x80\x02c__main__\nC\n)\x81q\x00h\x00K\x01s.";
        let value = value_from_slice(data, DeOptions::new()).unwrap();
        assert_eq!(value.object_ref().expect("object").inner().class_info(), ("__main__", "C"));
    }

    #[test]
    fn collections_mappings_decode_as_dicts() {
        let cases: [(&[u8], Value); 4] = [
            // defaultdict(int, {"a": 1})
            (
                b"\x80\x02ccollections\ndefaultdict\nq\x00c__builtin__\nlong\nq\x01\x85q\x02Rq\x03X\x01\x00\x00\x00aq\x04K\x01s.",
                pyobj!(d = {s = "a" => i = 1}),
            ),
            // OrderedDict({"b": 2})
            (
                b"\x80\x02ccollections\nOrderedDict\nq\x00)Rq\x01X\x01\x00\x00\x00bq\x02K\x02s.",
                pyobj!(d = {s = "b" => i = 2}),
            ),
            // Counter({"c": 3})
            (
                b"\x80\x02ccollections\nCounter\nq\x00}q\x01X\x01\x00\x00\x00cq\x02K\x03s\x85q\x03Rq\x04.",
                pyobj!(d = {s = "c" => i = 3}),
            ),
            // Python 2 OrderedDict([[1, 2], [3, 4]])
            (
                b"\x80\x02ccollections\nOrderedDict\nq\x00]q\x01(]q\x02(K\x01K\x02e]q\x03(K\x03K\x04ee\x85q\x04Rq\x05.",
                pyobj!(d = {i = 1 => i = 2, i = 3 => i = 4}),
            ),
        ];
        for (data, expected) in cases {
            assert_eq!(value_from_slice(data, DeOptions::new()).unwrap(), expected);
        }
    }

    #[test]
    fn dict_updates_keep_the_original_key() {
        let mut dict: crate::Dict = (0..20).map(|i| (HashableValue::I64(i), Value::I64(i))).collect();
        dict.extend(vec![(HashableValue::Bool(true), Value::I64(100))]);
        let mut batch: Vec<_> = (10..30).map(|i| (HashableValue::I64(i), Value::I64(-i))).collect();
        batch.push((HashableValue::Bool(false), Value::I64(-100)));
        dict.extend(batch);

        assert_eq!(dict.len(), 30);
        let keys: Vec<String> = dict.keys().take(2).map(ToString::to_string).collect();
        assert_eq!(keys, ["0", "1"]);
        assert_eq!(dict.get(&HashableValue::I64(0)), Some(&Value::I64(-100)));
        assert_eq!(dict.get(&HashableValue::I64(1)), Some(&Value::I64(100)));
        assert_eq!(dict.get(&HashableValue::I64(9)), Some(&Value::I64(9)));
        assert_eq!(dict.get(&HashableValue::I64(29)), Some(&Value::I64(-29)));
    }

    #[test]
    fn dicts_keep_insertion_order() {
        // pickle.dumps({"b": 1, "a": 2, 10: 3, 2: 4}, protocol=2)
        let data = b"\x80\x02}q\x00(X\x01\x00\x00\x00bq\x01K\x01X\x01\x00\x00\x00aq\x02K\x02K\nK\x03K\x02K\x04u.";
        let keys = |value: &Value| -> Vec<String> {
            let dict = value.dict_ref().expect("dict").inner();
            dict.keys().map(ToString::to_string).collect()
        };

        let value = value_from_slice(data, DeOptions::new()).unwrap();
        assert_eq!(keys(&value), [r#""b""#, r#""a""#, "10", "2"]);

        let written = value_to_vec(&value, SerOptions::new()).unwrap();
        let reread = value_from_slice(&written, DeOptions::new()).unwrap();
        assert_eq!(keys(&reread), [r#""b""#, r#""a""#, "10", "2"]);
    }

    #[test]
    fn duplicate_dict_keys_keep_the_first_position_and_last_value() {
        // {"b": 1, "a": 2, "b": 3} via SETITEMS, then 1 and True as one key.
        let data = b"\x80\x02}(X\x01\x00\x00\x00bK\x01X\x01\x00\x00\x00aK\x02X\x01\x00\x00\x00bK\x03K\x01K\x04\x88K\x05u.";
        let value = value_from_slice(data, DeOptions::new()).unwrap();
        let dict = value.dict_ref().expect("dict").inner();
        let entries: Vec<String> = dict.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        assert_eq!(entries, [r#""b": 3"#, r#""a": 2"#, "1: 5"]);
    }

    #[test]
    fn large_dicts_keep_order_and_find_keys() {
        let mut dict: crate::Dict = (0..100).rev().map(|i| (HashableValue::I64(i), Value::I64(i))).collect();
        dict.insert(HashableValue::F64(50.0), Value::None);

        assert_eq!(dict.len(), 100);
        assert_eq!(dict.keys().next(), Some(&HashableValue::I64(99)));
        assert_eq!(dict.as_slice()[49], (HashableValue::I64(50), Value::None));
        assert!((0..100).all(|i| dict.contains_key(&HashableValue::I64(i))));
        assert!(!dict.contains_key(&HashableValue::I64(100)));
    }

    #[test]
    fn batches_with_repeated_keys_keep_the_first_position() {
        // Batches of every path: linear, scratch table, and indexed.
        for len in [6, 20, 64, 200] {
            let mut dict = crate::Dict::new();
            dict.insert(HashableValue::I64(0), Value::None);
            let batch = (0..len).chain(0..len).map(|i| (HashableValue::I64(i), Value::I64(i)));
            dict.extend(batch.chain([(HashableValue::F64(1.0), Value::I64(-1))]));

            assert_eq!(dict.len(), len as usize, "len {len}");
            assert_eq!(dict.keys().next(), Some(&HashableValue::I64(0)), "len {len}");
            assert_eq!(dict.get(&HashableValue::I64(0)), Some(&Value::I64(0)), "len {len}");
            assert_eq!(dict.as_slice()[1], (HashableValue::I64(1), Value::I64(-1)), "len {len}");
        }
    }

    #[test]
    fn decoded_dicts_of_any_size_find_their_keys() {
        // Sizes around the index thresholds, with keys inserted in reverse.
        for len in [8, 9, 30, 64, 65, 2500] {
            let mut data = b"\x80\x02}(".to_vec();
            for i in (0..len).rev() {
                data.extend(b"J");
                data.extend((i as i32).to_le_bytes());
                data.extend(b"N");
            }
            data.extend(b"u.");

            let value = value_from_slice(&data, DeOptions::new()).unwrap();
            let mut dict = value.dict_ref().expect("dict").inner_mut();
            assert_eq!(dict.keys().next(), Some(&HashableValue::I64(len - 1)));
            assert!((0..len).all(|i| dict.contains_key(&HashableValue::I64(i))), "len {len}");
            assert_eq!(dict.insert(HashableValue::F64(3.0), Value::I64(3)), Some(Value::None));
            dict.insert(HashableValue::I64(len), Value::None);
            assert_eq!(dict.len() as i64, len + 1);
            assert_eq!(dict.get(&HashableValue::Bool(true)), Some(&Value::None));
        }
    }

    #[test]
    fn dict_equality_ignores_order() {
        for len in [3, 50] {
            let forward: crate::Dict = (0..len).map(|i| (HashableValue::I64(i), Value::I64(i))).collect();
            let backward: crate::Dict = (0..len).rev().map(|i| (HashableValue::I64(i), Value::I64(i))).collect();
            assert_eq!(forward, backward);

            let nested = |dict: &crate::Dict| {
                Value::List(vec![Value::Dict(crate::value::Shared::new(dict.clone()))].into())
            };
            assert_eq!(nested(&forward), nested(&backward));

            let mut a = DictObject::new("m".into(), "C".into());
            a.__setstate__(Value::Dict(forward.clone().into())).unwrap();
            let mut b = DictObject::new("m".into(), "C".into());
            b.__setstate__(Value::Dict(backward.clone().into())).unwrap();
            assert!(a.eq_dyn(&b));
            assert_eq!(a.cmp_dyn(&b), std::cmp::Ordering::Equal);
            let object = |o: DictObject| Value::Object(crate::value::Shared::new(Box::new(o)));
            assert_eq!(object(a), object(b));
        }

        let a: crate::Dict = [(hpyobj!(i = 1), pyobj!(i = 1)), (hpyobj!(i = 2), pyobj!(i = 2))].into_iter().collect();
        let b: crate::Dict = [(hpyobj!(i = 2), pyobj!(i = 1)), (hpyobj!(i = 1), pyobj!(i = 2))].into_iter().collect();
        assert_ne!(a, b);
    }

    #[test]
    fn equal_hashables_hash_equal() {
        use std::hash::BuildHasher;

        let state = std::hash::RandomState::new();
        let big: BigInt = BigInt::from(1) << 70;
        let groups = [
            vec![
                hpyobj!(i = 1),
                hpyobj!(b = True),
                hpyobj!(f = 1.0),
                hpyobj!(ii = BigInt::from(1)),
            ],
            vec![hpyobj!(i = 0), hpyobj!(f = -0.0), hpyobj!(b = False)],
            vec![hpyobj!(ii = big), hpyobj!(f = 2f64.powi(70))],
            vec![hpyobj!(t = (i = 1, f = 2.0)), hpyobj!(t = (b = True, i = 2))],
            vec![hpyobj!(fs = (i = 1, f = 2.5)), hpyobj!(fs = (f = 1.0, f = 2.5))],
        ];
        for group in groups {
            for value in &group {
                assert_eq!(value, &group[0]);
                assert_eq!(state.hash_one(value), state.hash_one(&group[0]), "{value:?}");
            }
        }

        let mut deep = HashableValue::Tuple(Vec::new().into());
        for _ in 0..100_000 {
            deep = HashableValue::Tuple(vec![deep].into());
        }
        let copy = deep.clone();
        assert_eq!(state.hash_one(&deep), state.hash_one(&copy));
    }

    #[derive(Clone, Debug)]
    struct ReduceParts;

    impl std::fmt::Display for ReduceParts {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            write!(f, "<ReduceParts>")
        }
    }

    impl PickleObject for ReduceParts {
        fn class_info(&self) -> (&str, &str) {
            ("m", "ReduceParts")
        }
        fn __reduce__(&self) -> crate::object::ReduceResult {
            crate::object::ReduceResult {
                module: "m".into(),
                class: "ReduceParts".into(),
                args: pyobj!(t = (i = 1, s = "arg", l = [i = 2])),
                state: Some(pyobj!(l = [t = (), d = {s = "k" => l = [n = None]}])),
                list_items: Some(vec![pyobj!(i = 1), pyobj!(l = [i = 2, t = (i = 3)])]),
                dict_items: Some(vec![
                    (hpyobj!(s = "a"), pyobj!(d = {i = 1 => l = []})),
                    (hpyobj!(t = (i = 1, fs = (i = 2))), pyobj!(n = None)),
                ]),
            }
        }
        fn eq_dyn(&self, other: &dyn PickleObject) -> bool {
            other.as_any().downcast_ref::<Self>().is_some()
        }
        fn cmp_dyn(&self, other: &dyn PickleObject) -> std::cmp::Ordering {
            self.class_info().cmp(&other.class_info())
        }
        fn clone_dyn(&self) -> Box<dyn PickleObject> {
            Box::new(self.clone())
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    // Values covering every writer path: chunked lists, dicts and sets, all
    // tuple arities, long ints and bytes, objects with every reduce part, and
    // the decoded fixtures (DictObjects, Weak back-edges, shared refs).
    fn writer_golden_values() -> Vec<Value> {
        let mut values = Vec::new();

        let mut fixtures: Vec<_> = std::fs::read_dir("test/data")
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "pickle"))
            .collect();
        fixtures.sort();
        for path in fixtures {
            let data = std::fs::read(&path).unwrap();
            if let Ok(value) = value_from_slice(&data, DeOptions::new()) {
                values.push(value);
            }
        }

        let long_list = Value::List((0..2500).map(Value::I64).collect::<Vec<_>>().into());
        let long_dict = Value::Dict(
            crate::value::Dict::from_iter(
                (0..2500).map(|i| (HashableValue::I64(i), pyobj!(l = [i = i, t = (i = i)]))),
            )
            .into(),
        );
        let long_set = Value::Set(BTreeSet::from_iter((0..2500).map(HashableValue::I64)).into());
        let long_frozenset = Value::FrozenSet(
            BTreeSet::from_iter(
                (0..1200).map(|i| HashableValue::Tuple(vec![HashableValue::I64(i)].into())),
            )
            .into(),
        );
        let tuples = Value::List(
            (0..6)
                .map(|len| {
                    let items = (0..len).map(|i| pyobj!(l = [i = i])).collect::<Vec<_>>();
                    Value::Tuple(items.into())
                })
                .collect::<Vec<_>>()
                .into(),
        );
        let hashable_tuples = Value::FrozenSet(
            BTreeSet::from_iter((0..6).map(|len| {
                let items = (0..len)
                    .map(|i| hpyobj!(fs = (i = i, t = (s = "x"))))
                    .collect::<Vec<_>>();
                HashableValue::Tuple(items.into())
            }))
            .into(),
        );
        let big: BigInt = BigInt::from(1) << 3000;
        let numbers = pyobj!(l = [
            ii = big,
            ii = (-big.clone()),
            ii = (BigInt::from(-128)),
            ii = (BigInt::from(255)),
            f = 1.5,
            b = True
        ]);
        let bytes = pyobj!(l = [bb = [7u8; 300], bb = b"short", s = "text"]);
        let mut outer = DictObject::new("m".into(), "Outer".into());
        let mut inner = DictObject::new("m".into(), "Inner".into());
        inner.__setstate__(pyobj!(d = {s = "x" => l = [i = 1]})).unwrap();
        outer
            .__setstate__(Value::Dict(
                crate::value::Dict::from_iter([(
                    hpyobj!(s = "inner"),
                    Value::Object(crate::value::Shared::new(Box::new(inner))),
                )])
                .into(),
            ))
            .unwrap();
        let objects = Value::List(
            vec![
                Value::Object(crate::value::Shared::new(Box::new(outer))),
                Value::Object(crate::value::Shared::new(Box::new(ReduceParts))),
            ]
            .into(),
        );
        values.extend([
            long_list,
            long_dict,
            long_set,
            long_frozenset,
            tuples,
            hashable_tuples,
            numbers,
            bytes,
            objects,
        ]);

        values
    }

    fn writer_golden_bytes() -> Vec<u8> {
        let mut out = Vec::new();
        for value in writer_golden_values() {
            for options in [SerOptions::new(), SerOptions::new().proto_v2()] {
                out.extend(value_to_vec(&value, options).unwrap());
            }
        }
        out
    }

    // value_writer_golden.bin holds the bytes `writer_golden_bytes` must
    // produce; regenerate it only for an intended change to the output.
    #[test]
    fn value_writer_output_is_stable() {
        let expected = std::fs::read("test/data/value_writer_golden.bin").unwrap();
        assert!(writer_golden_bytes() == expected, "value_to_vec output changed");
    }

    #[test]
    fn nan_tuples_are_not_shared() {
        // [(nan,), (nan,)]: two tuples that must stay unequal.
        let data = b"\x80\x02(G\x7f\xf8\x00\x00\x00\x00\x00\x00\x85G\x7f\xf8\x00\x00\x00\x00\x00\x00\x85l.";
        let value = value_from_slice(data, DeOptions::new()).unwrap();
        let list = value.list_ref().expect("list").inner();
        let (Value::Tuple(a), Value::Tuple(b)) = (&list[0], &list[1]) else {
            panic!("expected two tuples: {value:?}");
        };
        assert!(!a.ptr_eq(b));
        assert!(list[0] != list[1]);
    }

    #[test]
    fn formatting_a_mutably_borrowed_container_does_not_panic() {
        let inner = crate::value::Shared::new(vec![Value::I64(1)]);
        let value = Value::List(crate::value::Shared::new(vec![Value::List(inner.clone())]));
        let _guard = inner.inner_mut();
        assert_eq!(format!("{value:?}"), "List([<borrowed>])");
        assert_eq!(value.to_string(), "[<borrowed>]");
    }
}

mod heap {
    //! Per-thread heap accounting, so a test can bound the memory its own work
    //! uses while other tests run in parallel.

    use std::alloc::GlobalAlloc;
    use std::alloc::Layout;
    use std::alloc::System;
    use std::cell::Cell;

    thread_local! {
        static CURRENT: Cell<isize> = const { Cell::new(0) };
        static PEAK: Cell<isize> = const { Cell::new(0) };
    }

    struct CountingAlloc;

    #[global_allocator]
    static ALLOC: CountingAlloc = CountingAlloc;

    fn record(delta: isize) {
        // Fails only while the thread is being torn down.
        let _ = CURRENT.try_with(|current| {
            let now = current.get() + delta;
            current.set(now);
            let _ = PEAK.try_with(|peak| peak.set(peak.get().max(now)));
        });
    }

    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let ptr = unsafe { System.alloc(layout) };
            if !ptr.is_null() {
                record(layout.size() as isize);
            }
            ptr
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let ptr = unsafe { System.alloc_zeroed(layout) };
            if !ptr.is_null() {
                record(layout.size() as isize);
            }
            ptr
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) };
            record(-(layout.size() as isize));
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let new = unsafe { System.realloc(ptr, layout, new_size) };
            if !new.is_null() {
                record(new_size as isize - layout.size() as isize);
            }
            new
        }
    }

    /// Run `f`, returning its result and the peak heap growth on this thread
    /// while it ran.
    pub fn peak_during<T>(f: impl FnOnce() -> T) -> (T, usize) {
        let base = CURRENT.with(Cell::get);
        PEAK.with(|peak| peak.set(base));
        let result = f();
        let peak = PEAK.with(Cell::get) - base;

        (result, peak.max(0) as usize)
    }
}

// Deep values run on the default 2 MiB test thread stack, so any recursion
// proportional to depth overflows it.
mod deep_tests {
    use super::heap::peak_during;
    use crate::DeOptions;
    use crate::SerOptions;
    use crate::error::Error;
    use crate::error::ErrorCode;
    use crate::from_slice;
    use crate::value_from_slice;
    use crate::value_to_vec;
    use crate::Value;
    use crate::object::ObjectConstructionInfo;
    use crate::object::PickleObject;
    use crate::object::ReduceResult;
    use crate::value::Shared;
    use crate::value::SharedFrozen;
    use serde::de::IgnoredAny;
    use std::cell::Cell;
    use std::cell::RefCell;
    use std::fmt;
    use std::rc::Rc;
    use std::rc::Weak;

    const DEEP: usize = 1_000_000;
    const DEEP_HASHABLE: usize = 100_000;
    const MIB: usize = 1 << 20;

    /// Decode, compare, format, search, write, re-read and drop a deep value.
    fn exercise(data: &[u8]) {
        let value = value_from_slice(data, DeOptions::new()).unwrap();
        let copy = value_from_slice(data, DeOptions::new()).unwrap();
        assert!(value == value.clone());
        assert!(value == copy);
        drop(copy);

        assert!(!value.to_string().is_empty());
        assert!(!format!("{value:?}").is_empty());
        assert!(!value.contains_nan());

        let written = value_to_vec(&value, SerOptions::new()).unwrap();
        let reread = value_from_slice(&written, DeOptions::new()).unwrap();
        assert!(reread == value);
    }

    /// `n` objects of class `__main__.C`, each holding the next as state
    /// entry `0`, left on the stack.
    fn object_chain(n: usize) -> Vec<u8> {
        [
            b"c__main__\nC\nq\x00)\x81".as_slice(),
            &b"K\x00h\x00)\x81".repeat(n - 1),
            &b"s".repeat(n - 1),
        ]
        .concat()
    }

    /// `n` nested frozensets, left on the stack.
    fn frozenset_chain(n: usize) -> Vec<u8> {
        [b"(".repeat(n), b"\x91".repeat(n)].concat()
    }

    /// `n` nested 1-tuples around an empty tuple, left on the stack.
    fn tuple_chain(n: usize) -> Vec<u8> {
        [b")".as_slice(), &b"\x85".repeat(n)].concat()
    }

    #[test]
    fn deep_lists() {
        let data = [b"\x80\x02".as_slice(), &b"]".repeat(DEEP), &b"a".repeat(DEEP - 1), b"."].concat();
        exercise(&data);

        let value = value_from_slice(&data, DeOptions::new()).unwrap();
        let innermost_differs = [
            b"\x80\x02".as_slice(),
            &b"]".repeat(DEEP),
            b"K\x01a",
            &b"a".repeat(DEEP - 1),
            b".",
        ]
        .concat();
        assert!(value != value_from_slice(&innermost_differs, DeOptions::new()).unwrap());
    }

    #[test]
    fn deep_dicts() {
        let data = [
            b"\x80\x02}".as_slice(),
            &b"K\x00}".repeat(DEEP - 1),
            &b"s".repeat(DEEP - 1),
            b".",
        ]
        .concat();
        exercise(&data);
    }

    // Sets hold only hashable values, so they nest only through frozensets
    // and tuples (see `deep_frozensets`); here every level of a deep list
    // holds a set.
    #[test]
    fn deep_lists_holding_sets() {
        let data = [
            b"\x80\x04".as_slice(),
            &b"](\x8f".repeat(DEEP),
            &b"e".repeat(DEEP),
            b".",
        ]
        .concat();
        exercise(&data);
    }

    #[test]
    fn deep_dict_objects() {
        let data = [b"\x80\x02".as_slice(), &object_chain(DEEP), b"."].concat();
        exercise(&data);
    }

    #[test]
    fn deep_dict_object_as_key() {
        let data = [b"\x80\x02}".as_slice(), &object_chain(DEEP_HASHABLE), b"K\x01s."].concat();
        exercise(&data);
    }

    #[test]
    fn deep_tuples() {
        let data = [b"\x80\x02".as_slice(), &tuple_chain(DEEP_HASHABLE), b"."].concat();
        exercise(&data);

        let key = [b"\x80\x02}".as_slice(), &tuple_chain(DEEP_HASHABLE), b"K\x01s."].concat();
        exercise(&key);
    }

    #[test]
    fn deep_tuples_decode_in_linear_memory() {
        let data = [b"\x80\x02".as_slice(), &tuple_chain(DEEP_HASHABLE), b"."].concat();
        let (value, peak) = peak_during(|| value_from_slice(&data, DeOptions::new()));
        value.unwrap();
        assert!(peak < 64 * MIB, "peak heap {peak} bytes");
    }

    #[test]
    fn deep_frozensets() {
        let data = [b"\x80\x04".as_slice(), &frozenset_chain(DEEP_HASHABLE), b"."].concat();
        exercise(&data);

        let in_set = [
            b"\x80\x04\x8f(".as_slice(),
            &frozenset_chain(DEEP_HASHABLE),
            b"\x90.",
        ]
        .concat();
        exercise(&in_set);
    }

    #[test]
    fn deep_marks_decode_in_linear_memory() {
        // Every TUPLE closes one MARK, building nested tuples.
        let n = 100_000;
        let data = [b"\x80\x02".as_slice(), &b"(".repeat(n), &b"t".repeat(n), b"."].concat();
        let (value, peak) = peak_during(|| value_from_slice(&data, DeOptions::new()));
        value.unwrap();
        assert!(peak < 64 * MIB, "peak heap {peak} bytes");
    }

    #[test]
    fn deeply_nested_global_tuples() {
        let data = [b"\x80\x02cmymod\nMyClass\n".as_slice(), &b"\x85".repeat(DEEP_HASHABLE), b"."].concat();
        assert!(matches!(
            value_from_slice(&data, DeOptions::new()),
            Err(Error::Syntax(ErrorCode::UnresolvedGlobal))
        ));
        let value = value_from_slice(&data, DeOptions::new().replace_unresolved_globals()).unwrap();
        assert!(value.is_tuple());
    }

    #[test]
    fn shared_subtrees_are_walked_once() {
        // A dict keyed by t64, where t0 = () and t(i+1) = (ti, ti): 2^64 paths
        // through 65 tuples.
        let data = [
            b"\x80\x02})".as_slice(),
            &b"2\x86".repeat(64),
            b"K\x01s.",
        ]
        .concat();
        let value = value_from_slice(&data, DeOptions::new()).unwrap();
        assert!(!value.contains_nan());
        assert!(value_from_slice(&data, DeOptions::new().max_depth(66)).is_ok());
        assert!(matches!(
            value_from_slice(&data, DeOptions::new().max_depth(65)),
            Err(Error::Syntax(ErrorCode::NestingTooDeep(65)))
        ));
    }

    #[test]
    fn max_depth_accepts_the_limit_and_rejects_deeper() {
        // (pickle, depth): [[[]]]; l = [[]] in [l, [[l]]]; {(((1,),),): [1]}.
        let cases: [(&[u8], usize); 4] = [
            (b"\x80\x02K\x01.", 0),
            (b"\x80\x02]]]aa.", 3),
            (b"\x80\x02]q\x00(]q\x01]q\x02a]q\x03]q\x04h\x01aae.", 5),
            (b"\x80\x02}q\x00K\x01\x85q\x01\x85q\x02\x85q\x03]q\x04K\x01as.", 4),
        ];
        for (data, depth) in cases {
            assert!(value_from_slice(data, DeOptions::new().max_depth(depth)).is_ok());
            assert!(from_slice::<IgnoredAny>(data, DeOptions::new().max_depth(depth)).is_ok());
            let Some(shallower) = depth.checked_sub(1) else {
                continue;
            };
            let too_deep = |result: Result<(), Error>| {
                matches!(result, Err(Error::Syntax(ErrorCode::NestingTooDeep(limit))) if limit == shallower)
            };
            assert!(too_deep(value_from_slice(data, DeOptions::new().max_depth(shallower)).map(drop)));
            assert!(too_deep(
                from_slice::<IgnoredAny>(data, DeOptions::new().max_depth(shallower)).map(drop)
            ));
        }
    }

    #[test]
    fn max_depth_guards_typed_decoding_of_deep_input() {
        let data = [b"\x80\x02".as_slice(), &b"]".repeat(DEEP), &b"a".repeat(DEEP - 1), b"."].concat();
        let options = DeOptions::new().max_depth(100);
        assert!(matches!(
            from_slice::<serde_json::Value>(&data, options.clone()),
            Err(Error::Syntax(ErrorCode::NestingTooDeep(100)))
        ));
        assert!(matches!(
            value_from_slice(&data, options),
            Err(Error::Syntax(ErrorCode::NestingTooDeep(100)))
        ));
    }

    /// A custom object that keeps its BUILD state and reduces to it.
    #[derive(Clone, Debug, Default)]
    struct StateHolder {
        state: Option<Value>,
    }

    impl fmt::Display for StateHolder {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "<StateHolder>")
        }
    }

    impl PickleObject for StateHolder {
        fn __setstate__(&mut self, state: Value) -> crate::Result<()> {
            self.state = Some(state);
            Ok(())
        }
        fn class_info(&self) -> (&str, &str) {
            ("__main__", "S")
        }
        fn __reduce__(&self) -> ReduceResult {
            ReduceResult {
                module: "__main__".into(),
                class: "S".into(),
                args: Value::Tuple(Vec::new().into()),
                state: self.state.clone(),
                list_items: None,
                dict_items: None,
            }
        }
        fn eq_dyn(&self, other: &dyn PickleObject) -> bool {
            other
                .as_any()
                .downcast_ref::<Self>()
                .is_some_and(|other| self.state == other.state)
        }
        fn cmp_dyn(&self, other: &dyn PickleObject) -> std::cmp::Ordering {
            self.class_info().cmp(&other.class_info())
        }
        fn clone_dyn(&self) -> Box<dyn PickleObject> {
            Box::new(self.clone())
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    fn state_holders() -> DeOptions {
        DeOptions::new().object_factory(Rc::new(|info: ObjectConstructionInfo| {
            (info.class == "S").then(|| Box::new(StateHolder::default()) as Box<dyn PickleObject>)
        }))
    }

    /// `n` `StateHolder`s, each with the next as its state.
    fn state_holder_chain(n: usize) -> Vec<u8> {
        [
            b"\x80\x02c__main__\nS\nq\x00)\x81".as_slice(),
            &b"h\x00)\x81".repeat(n - 1),
            &b"b".repeat(n - 1),
            b".",
        ]
        .concat()
    }

    #[test]
    fn custom_objects_count_one_level_above_their_state() {
        let cases = [
            (b"\x80\x02c__main__\nS\n)\x81K\x01b.".to_vec(), 1),
            (state_holder_chain(10), 10),
        ];
        for (data, depth) in cases {
            let at_limit = state_holders().max_depth(depth);
            assert!(value_from_slice(&data, at_limit.clone()).is_ok());
            assert!(from_slice::<IgnoredAny>(&data, at_limit).is_ok());

            let below = state_holders().max_depth(depth - 1);
            let too_deep = |result: Result<(), Error>| {
                matches!(result, Err(Error::Syntax(ErrorCode::NestingTooDeep(limit))) if limit == depth - 1)
            };
            assert!(too_deep(value_from_slice(&data, below.clone()).map(drop)));
            assert!(too_deep(from_slice::<IgnoredAny>(&data, below).map(drop)));
        }

        let long = state_holder_chain(1000);
        assert!(matches!(
            from_slice::<IgnoredAny>(&long, state_holders().max_depth(100)),
            Err(Error::Syntax(ErrorCode::NestingTooDeep(100)))
        ));
    }

    #[test]
    fn deep_values_drop_while_every_level_has_a_weak() {
        let mut tuple_weaks = Vec::with_capacity(DEEP);
        let mut tuples = Value::Tuple(SharedFrozen::new(Vec::new()));
        let mut list_weaks = Vec::with_capacity(DEEP);
        let mut lists = Value::List(Shared::new(Vec::new()));
        for _ in 0..DEEP {
            if let (Value::Tuple(t), Value::List(l)) = (&tuples, &lists) {
                tuple_weaks.push(Rc::downgrade(t.rc_ref()));
                list_weaks.push(l.downgrade());
            }
            tuples = Value::Tuple(SharedFrozen::new(vec![tuples]));
            lists = Value::List(Shared::new(vec![lists]));
        }

        drop(tuples);
        drop(lists);
        assert!(tuple_weaks.iter().all(|weak| weak.upgrade().is_none()));
        assert!(list_weaks.iter().all(|weak| weak.upgrade().is_none()));
    }

    /// Records, when dropped, whether a `Weak` to a container still upgrades.
    #[derive(Clone, Debug)]
    struct UpgradeProbe {
        target: Weak<RefCell<Vec<Value>>>,
        upgraded: Rc<Cell<Option<bool>>>,
    }

    impl Drop for UpgradeProbe {
        fn drop(&mut self) {
            self.upgraded.set(Some(self.target.upgrade().is_some()));
        }
    }

    impl fmt::Display for UpgradeProbe {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "<UpgradeProbe>")
        }
    }

    impl PickleObject for UpgradeProbe {
        fn class_info(&self) -> (&str, &str) {
            ("__main__", "UpgradeProbe")
        }
        fn __reduce__(&self) -> ReduceResult {
            ReduceResult {
                module: "__main__".into(),
                class: "UpgradeProbe".into(),
                args: Value::Tuple(Vec::new().into()),
                state: None,
                list_items: None,
                dict_items: None,
            }
        }
        fn eq_dyn(&self, _other: &dyn PickleObject) -> bool {
            false
        }
        fn cmp_dyn(&self, other: &dyn PickleObject) -> std::cmp::Ordering {
            self.class_info().cmp(&other.class_info())
        }
        fn clone_dyn(&self) -> Box<dyn PickleObject> {
            Box::new(self.clone())
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    #[test]
    fn dropped_container_cannot_be_upgraded_by_a_nested_destructor() {
        // [[probe]], where the probe holds a Weak to the outer list.
        let upgraded = Rc::new(Cell::new(None));
        let outer = Shared::new(Vec::new());
        let probe = UpgradeProbe {
            target: outer.downgrade(),
            upgraded: Rc::clone(&upgraded),
        };
        let inner = Value::List(Shared::new(vec![Value::Object(Shared::new(Box::new(probe)))]));
        outer.inner_mut().push(inner);

        drop(Value::List(outer));
        assert_eq!(upgraded.get(), Some(false));
    }
}
