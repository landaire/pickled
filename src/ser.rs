// Copyright (c) 2015-2021 Georg Brandl.  Licensed under the Apache License,
// Version 2.0 <LICENSE-APACHE or http://www.apache.org/licenses/LICENSE-2.0>
// or the MIT license <LICENSE-MIT or http://opensource.org/licenses/MIT>, at
// your option. This file may not be copied, modified, or distributed except
// according to those terms.

//! Pickle serialization

use byteorder::BigEndian;
use byteorder::LittleEndian;
use byteorder::WriteBytesExt;
use num_bigint::BigInt;
use num_traits::Signed;
use num_traits::ToPrimitive;
use serde::ser;
use serde::ser::Serialize;
use serde::ser::SerializeMap;
use serde::ser::SerializeSeq;
use serde::ser::SerializeTuple;
use std::collections::BTreeSet;
use std::collections::btree_set;
use std::io;

use super::consts::*;
use super::error::Error;
use super::error::Result;
use super::value::Dict;
use super::value::HashableValue;
use super::value::Shared;
use super::value::SharedFrozen;
use super::value::Value;
use crate::object::ReduceResult;

/// Supported pickle protocols for writing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum PickleProto {
    V2,
    #[default]
    V3,
}

/// Options for serializing.
#[derive(Clone, Debug, Default)]
pub struct SerOptions {
    proto: PickleProto,
    compat_enum_repr: bool,
}

impl SerOptions {
    /// Construct with default options:
    ///
    /// - use pickle protocol v3
    /// - use the serde-standard Enum representation
    pub fn new() -> Self {
        Default::default()
    }

    /// Set the used pickle protocol to v2.
    pub fn proto_v2(mut self) -> Self {
        self.proto = PickleProto::V2;
        self
    }

    /// Switch Enum serialization to the representation used up to serde-pickle 0.6.
    ///
    /// "serde standard" representation (now default):
    /// ```text
    ///   Variant           ->  'Variant'
    ///   Variant(T)        ->  {'Variant': T}
    ///   Variant(T1, T2)   ->  {'Variant': [T1, T2]}
    ///   Variant { x: T }  ->  {'Variant': {'x': T}}
    /// ```
    ///
    /// "compat" representation:
    /// ```text
    ///   Variant           ->  ('Variant',)
    ///   Variant(T)        ->  ('Variant', T)
    ///   Variant(T1, T2)   ->  ('Variant', [T1, T2])
    ///   Variant { x: T }  ->  ('Variant', {'x': T})
    /// ```
    ///
    /// When deserializing, `serde-pickle` can handle both representations.
    pub fn compat_enum_repr(mut self) -> Self {
        self.compat_enum_repr = true;
        self
    }
}

/// A structure for serializing Rust values into a Pickle stream.
pub struct Serializer<W> {
    writer: W,
    options: SerOptions,
}

impl<W: io::Write> Serializer<W> {
    pub fn new(writer: W, options: SerOptions) -> Self {
        Serializer { writer, options }
    }

    /// Unwrap the `Writer` from the `Serializer`.
    pub fn into_inner(self) -> W {
        self.writer
    }

    #[inline]
    fn write_opcode(&mut self, opcode: Opcode) -> Result<()> {
        self.writer.write_all(&[opcode.into()]).map_err(From::from)
    }

    fn serialize_hashable_value(&mut self, value: &HashableValue) -> Result<()> {
        let stack = self.begin_hashable(value)?.into_iter().collect();
        self.write_hashables(stack)
    }

    /// Write hashable containers with an explicit stack, so deep values do
    /// not recurse.
    fn write_hashables<'a>(&mut self, mut stack: Vec<HashableFrame<'a>>) -> Result<()> {
        while let Some(frame) = stack.last_mut() {
            let item = match frame {
                HashableFrame::Tuple(items, idx) => {
                    let Some(item) = items.get(*idx) else {
                        self.write_opcode(tuple_close(items.len()))?;
                        stack.pop();
                        continue;
                    };
                    *idx += 1;
                    item
                }
                HashableFrame::Set(items, count) => {
                    let Some(item) = items.next() else {
                        self.write_opcode(Opcode::Appends)?;
                        self.write_opcode(Opcode::Tuple1)?;
                        self.write_opcode(Opcode::Reduce)?;
                        stack.pop();
                        continue;
                    };
                    if *count % 1000 == 999 {
                        self.write_opcode(Opcode::Appends)?;
                        self.write_opcode(Opcode::Mark)?;
                    }
                    *count += 1;
                    item
                }
            };
            stack.extend(self.begin_hashable(item)?);
        }

        Ok(())
    }

    /// Write a scalar, or the opening of a container and return its frame.
    fn begin_hashable<'a>(&mut self, value: &'a HashableValue) -> Result<Option<HashableFrame<'a>>> {
        use serde::Serializer;
        match value {
            HashableValue::None => self.serialize_unit()?,
            HashableValue::Bool(b) => self.serialize_bool(*b)?,
            HashableValue::I64(i) => self.serialize_i64(*i)?,
            HashableValue::F64(f) => self.serialize_f64(*f)?,
            HashableValue::Bytes(b) => self.serialize_bytes(b.inner())?,
            HashableValue::String(s) => self.serialize_str(s.inner())?,
            HashableValue::Int(i) => self.serialize_bigint(i)?,
            HashableValue::FrozenSet(s) => {
                self.write_set_header(b"frozenset")?;
                return Ok(Some(HashableFrame::Set(s.inner().iter(), 0)));
            }
            HashableValue::Tuple(t) => {
                let items = t.inner().as_slice();
                if !self.open_tuple(items.len())? {
                    return Ok(None);
                }
                return Ok(Some(HashableFrame::Tuple(items, 0)));
            }
        }

        Ok(None)
    }

    /// Write a value with an explicit stack, so deep values do not recurse.
    fn serialize_value(&mut self, value: &Value) -> Result<()> {
        let mut stack: Vec<ValueFrame> = self.begin_value(value)?.into_iter().collect();
        while let Some(frame) = stack.last_mut() {
            match self.step(frame)? {
                WriteStep::Descend(child) => stack.extend(child),
                WriteStep::Finished => {
                    stack.pop();
                }
            }
        }

        Ok(())
    }

    /// Write a scalar, or the opening of a container and return its frame.
    fn begin_value(&mut self, value: &Value) -> Result<Option<ValueFrame>> {
        use serde::Serializer;
        match value {
            Value::None => self.serialize_unit()?,
            Value::Bool(b) => self.serialize_bool(*b)?,
            Value::I64(i) => self.serialize_i64(*i)?,
            Value::F64(f) => self.serialize_f64(*f)?,
            Value::Bytes(b) => self.serialize_bytes(b.inner())?,
            Value::String(s) => self.serialize_str(s.inner())?,
            Value::Int(i) => self.serialize_bigint(i)?,
            Value::List(l) => {
                self.write_opcode(Opcode::EmptyList)?;
                return Ok(Some(ValueFrame::List(l.clone(), 0)));
            }
            Value::Dict(d) => {
                self.write_opcode(Opcode::EmptyDict)?;
                self.write_opcode(Opcode::Mark)?;
                return Ok(Some(ValueFrame::Dict(d.clone(), 0)));
            }
            Value::Tuple(t) => {
                if !self.open_tuple(t.inner().len())? {
                    return Ok(None);
                }
                return Ok(Some(ValueFrame::Tuple(t.clone(), 0)));
            }
            Value::Set(s) => self.serialize_set(&s.inner(), b"set")?,
            Value::FrozenSet(s) => self.serialize_set(s.inner(), b"frozenset")?,
            Value::Object(o) => {
                let reduce = o.inner().__reduce__();
                self.write_opcode(Opcode::Global)?;
                self.writer.write_all(reduce.module.as_bytes())?;
                self.writer.write_all(b"\n")?;
                self.writer.write_all(reduce.class.as_bytes())?;
                self.writer.write_all(b"\n")?;
                return Ok(Some(ValueFrame::Object(Box::new(reduce), ObjectPart::Args)));
            }
            // A recursive back-edge has no finite serialization; emit None
            // rather than following `upgrade()` (which would recurse forever).
            Value::Weak(_) => self.serialize_unit()?,
        }

        Ok(None)
    }

    /// Write the next part of a container: its next child, or its end.
    fn step(&mut self, frame: &mut ValueFrame) -> Result<WriteStep> {
        match frame {
            ValueFrame::List(list, idx) => {
                let list = list.inner();
                if *idx > 0 && (*idx % 1000 == 0 || *idx == list.len()) {
                    self.write_opcode(Opcode::Appends)?;
                }
                let Some(item) = list.get(*idx) else {
                    return Ok(WriteStep::Finished);
                };
                if *idx % 1000 == 0 {
                    self.write_opcode(Opcode::Mark)?;
                }
                *idx += 1;
                self.begin_value(item).map(WriteStep::Descend)
            }
            ValueFrame::Tuple(tuple, idx) => {
                let items = tuple.inner();
                let Some(item) = items.get(*idx) else {
                    self.write_opcode(tuple_close(items.len()))?;
                    return Ok(WriteStep::Finished);
                };
                *idx += 1;
                self.begin_value(item).map(WriteStep::Descend)
            }
            ValueFrame::Dict(dict, idx) => {
                let dict = dict.inner();
                let Some((key, value)) = dict.as_slice().get(*idx) else {
                    self.write_opcode(Opcode::SetItems)?;
                    return Ok(WriteStep::Finished);
                };
                if *idx % 1000 == 999 {
                    self.write_opcode(Opcode::SetItems)?;
                    self.write_opcode(Opcode::Mark)?;
                }
                *idx += 1;
                self.serialize_hashable_value(key)?;
                self.begin_value(value).map(WriteStep::Descend)
            }
            ValueFrame::Object(reduce, part) => self.step_object(reduce, part),
        }
    }

    /// Emit an object as GLOBAL, args and NEWOBJ, then APPENDS for list
    /// items, SETITEMS for dict items, and BUILD for state, each if present.
    fn step_object(&mut self, reduce: &ReduceResult, part: &mut ObjectPart) -> Result<WriteStep> {
        let list_items = reduce.list_items.as_deref().unwrap_or_default();
        let dict_items = reduce.dict_items.as_deref().unwrap_or_default();
        match *part {
            ObjectPart::Args => {
                *part = ObjectPart::NewObj;
                return self.begin_value(&reduce.args).map(WriteStep::Descend);
            }
            ObjectPart::NewObj => {
                self.write_opcode(Opcode::NewObj)?;
                if !list_items.is_empty() {
                    self.write_opcode(Opcode::Mark)?;
                }
                *part = ObjectPart::ListItems(0);
            }
            ObjectPart::ListItems(idx) => {
                if let Some(item) = list_items.get(idx) {
                    *part = ObjectPart::ListItems(idx + 1);
                    return self.begin_value(item).map(WriteStep::Descend);
                }
                if !list_items.is_empty() {
                    self.write_opcode(Opcode::Appends)?;
                }
                if !dict_items.is_empty() {
                    self.write_opcode(Opcode::Mark)?;
                }
                *part = ObjectPart::DictItems(0);
            }
            ObjectPart::DictItems(idx) => {
                if let Some((key, value)) = dict_items.get(idx) {
                    *part = ObjectPart::DictItems(idx + 1);
                    self.serialize_hashable_value(key)?;
                    return self.begin_value(value).map(WriteStep::Descend);
                }
                if !dict_items.is_empty() {
                    self.write_opcode(Opcode::SetItems)?;
                }
                *part = ObjectPart::Build;
                if let Some(state) = &reduce.state {
                    return self.begin_value(state).map(WriteStep::Descend);
                }
            }
            ObjectPart::Build => {
                if reduce.state.is_some() {
                    self.write_opcode(Opcode::Build)?;
                }
                return Ok(WriteStep::Finished);
            }
        }

        Ok(WriteStep::Descend(None))
    }

    /// Open a tuple of `len` items. Returns false for an empty tuple, which
    /// is complete once opened.
    fn open_tuple(&mut self, len: usize) -> Result<bool> {
        match len {
            0 => {
                self.write_opcode(Opcode::EmptyTuple)?;
                Ok(false)
            }
            1..=3 => Ok(true),
            _ => {
                self.write_opcode(Opcode::Mark)?;
                Ok(true)
            }
        }
    }

    fn serialize_bigint(&mut self, i: &BigInt) -> Result<()> {
        let bytes = if i.is_negative() {
            let n_bytes = i.to_bytes_le().1.len();
            let pos = i + (BigInt::from(1) << (n_bytes * 8));
            let mut bytes = pos.to_bytes_le().1;
            while bytes.len() < n_bytes {
                bytes.push(0x00);
            }
            if *bytes.last().unwrap() < 0x80 {
                bytes.push(0xff);
            }
            bytes
        } else {
            let mut bytes = i.to_bytes_le().1;
            if *bytes.last().unwrap() >= 0x80 {
                bytes.push(0x00);
            }
            bytes
        };
        if bytes.len() < 256 {
            self.write_opcode(Opcode::Long1)?;
            self.writer.write_u8(bytes.len() as u8)?;
        } else {
            self.write_opcode(Opcode::Long4)?;
            self.writer.write_u32::<LittleEndian>(bytes.len() as u32)?;
        }
        self.writer.write_all(&bytes).map_err(From::from)
    }

    fn write_set_header(&mut self, name: &[u8]) -> Result<()> {
        self.write_opcode(Opcode::Global)?;
        if self.options.proto == PickleProto::V3 {
            self.writer.write_all(b"builtins\n")?;
        } else {
            self.writer.write_all(b"__builtin__\n")?;
        }
        self.writer.write_all(name)?;
        self.writer.write_all(b"\n")?;
        self.write_opcode(Opcode::EmptyList)?;
        self.write_opcode(Opcode::Mark)
    }

    fn serialize_set(&mut self, items: &BTreeSet<HashableValue>, name: &[u8]) -> Result<()> {
        self.write_set_header(name)?;
        self.write_hashables(vec![HashableFrame::Set(items.iter(), 0)])
    }
}

/// The opcode that closes a tuple of `len` items.
fn tuple_close(len: usize) -> Opcode {
    match len {
        1 => Opcode::Tuple1,
        2 => Opcode::Tuple2,
        3 => Opcode::Tuple3,
        _ => Opcode::Tuple,
    }
}

/// A hashable container being written: its items and how many were written.
enum HashableFrame<'a> {
    Tuple(&'a [HashableValue], usize),
    Set(btree_set::Iter<'a, HashableValue>, usize),
}

/// A container being written, holding its own reference so the writer's
/// stack does not borrow the value.
enum ValueFrame {
    List(Shared<Vec<Value>>, usize),
    Tuple(SharedFrozen<Vec<Value>>, usize),
    Dict(Shared<Dict>, usize),
    Object(Box<ReduceResult>, ObjectPart),
}

/// The next part of an object's `__reduce__` result to write.
#[derive(Clone, Copy)]
enum ObjectPart {
    Args,
    NewObj,
    ListItems(usize),
    DictItems(usize),
    Build,
}

enum WriteStep {
    // A child to write before the frame continues, if it is a container.
    Descend(Option<ValueFrame>),
    Finished,
}

pub struct Compound<'a, W: io::Write + 'a> {
    ser: &'a mut Serializer<W>,
    state: Option<usize>,
}

impl<'a, W: io::Write> ser::SerializeSeq for Compound<'a, W> {
    type Ok = ();
    type Error = Error;

    #[inline]
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut *self.ser)?;
        // Batch appends as in Python pickle
        *self.state.as_mut().unwrap() += 1;
        if self.state.unwrap() == 1000 {
            self.ser.write_opcode(Opcode::Appends)?;
            self.ser.write_opcode(Opcode::Mark)?;
            self.state = Some(0);
        }
        Ok(())
    }

    #[inline]
    fn end(self) -> Result<()> {
        if self.state.is_some() {
            self.ser.write_opcode(Opcode::Appends)?;
        }
        Ok(())
    }
}

impl<'a, W: io::Write> ser::SerializeTuple for Compound<'a, W> {
    type Ok = ();
    type Error = Error;

    #[inline]
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut *self.ser)
    }

    #[inline]
    fn end(self) -> Result<()> {
        if self.state.is_some() {
            self.ser.write_opcode(Opcode::Tuple)?;
        }
        Ok(())
    }
}

impl<'a, W: io::Write> ser::SerializeTupleStruct for Compound<'a, W> {
    type Ok = ();
    type Error = Error;

    #[inline]
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        ser::SerializeTuple::serialize_element(self, value)
    }

    #[inline]
    fn end(self) -> Result<()> {
        ser::SerializeTuple::end(self)
    }
}

impl<'a, W: io::Write> ser::SerializeTupleVariant for Compound<'a, W> {
    type Ok = ();
    type Error = Error;

    #[inline]
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut *self.ser)
    }

    #[inline]
    fn end(self) -> Result<()> {
        self.ser.write_opcode(Opcode::Appends)?;
        if self.ser.options.compat_enum_repr {
            self.ser.write_opcode(Opcode::Tuple2)
        } else {
            self.ser.write_opcode(Opcode::SetItem)
        }
    }
}

impl<'a, W: io::Write> ser::SerializeMap for Compound<'a, W> {
    type Ok = ();
    type Error = Error;

    #[inline]
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
        key.serialize(&mut *self.ser)
    }

    #[inline]
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut *self.ser)?;
        // Batch appends as in Python pickle
        *self.state.as_mut().unwrap() += 1;
        if self.state.unwrap() == 1000 {
            self.ser.write_opcode(Opcode::SetItems)?;
            self.ser.write_opcode(Opcode::Mark)?;
            self.state = Some(0);
        }
        Ok(())
    }

    #[inline]
    fn end(self) -> Result<()> {
        if self.state.is_some() {
            self.ser.write_opcode(Opcode::SetItems)?;
        }
        Ok(())
    }
}

impl<'a, W: io::Write> ser::SerializeStruct for Compound<'a, W> {
    type Ok = ();
    type Error = Error;

    #[inline]
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<()> {
        ser::SerializeMap::serialize_key(self, key)?;
        ser::SerializeMap::serialize_value(self, value)
    }

    #[inline]
    fn end(self) -> Result<()> {
        ser::SerializeMap::end(self)
    }
}

impl<'a, W: io::Write> ser::SerializeStructVariant for Compound<'a, W> {
    type Ok = ();
    type Error = Error;

    #[inline]
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<()> {
        ser::SerializeStruct::serialize_field(self, key, value)
    }

    #[inline]
    fn end(self) -> Result<()> {
        if self.state.is_some() {
            self.ser.write_opcode(Opcode::SetItems)?;
        }
        if self.ser.options.compat_enum_repr {
            self.ser.write_opcode(Opcode::Tuple2)
        } else {
            self.ser.write_opcode(Opcode::SetItem)
        }
    }
}

impl<'a, W: io::Write> ser::Serializer for &'a mut Serializer<W> {
    type Ok = ();
    type Error = Error;

    type SerializeSeq = Compound<'a, W>;
    type SerializeTuple = Self::SerializeSeq;
    type SerializeTupleStruct = Self::SerializeTuple;
    type SerializeTupleVariant = Self::SerializeTuple;
    type SerializeMap = Compound<'a, W>;
    type SerializeStruct = Self::SerializeMap;
    type SerializeStructVariant = Self::SerializeMap;

    #[inline]
    fn serialize_bool(self, value: bool) -> Result<()> {
        self.write_opcode(if value {
            Opcode::NewTrue
        } else {
            Opcode::NewFalse
        })
    }

    #[inline]
    fn serialize_i8(self, value: i8) -> Result<()> {
        if value > 0 {
            self.write_opcode(Opcode::BinInt1)?;
            self.writer.write_i8(value).map_err(From::from)
        } else {
            self.write_opcode(Opcode::BinInt)?;
            self.writer
                .write_i32::<LittleEndian>(value.into())
                .map_err(From::from)
        }
    }

    #[inline]
    fn serialize_i16(self, value: i16) -> Result<()> {
        if value > 0 {
            self.write_opcode(Opcode::BinInt2)?;
            self.writer
                .write_i16::<LittleEndian>(value)
                .map_err(From::from)
        } else {
            self.write_opcode(Opcode::BinInt)?;
            self.writer
                .write_i32::<LittleEndian>(value.into())
                .map_err(From::from)
        }
    }

    #[inline]
    fn serialize_i32(self, value: i32) -> Result<()> {
        self.write_opcode(Opcode::BinInt)?;
        self.writer
            .write_i32::<LittleEndian>(value)
            .map_err(From::from)
    }

    #[inline]
    fn serialize_i64(self, value: i64) -> Result<()> {
        if (-0x8000_0000..0x8000_0000).contains(&value) {
            self.write_opcode(Opcode::BinInt)?;
            self.writer
                .write_i32::<LittleEndian>(value as i32)
                .map_err(From::from)
        } else {
            self.write_opcode(Opcode::Long1)?;
            self.writer.write_i8(8)?;
            self.writer
                .write_i64::<LittleEndian>(value)
                .map_err(From::from)
        }
    }

    #[inline]
    fn serialize_u8(self, value: u8) -> Result<()> {
        self.write_opcode(Opcode::BinInt1)?;
        self.writer.write_u8(value).map_err(From::from)
    }

    #[inline]
    fn serialize_u16(self, value: u16) -> Result<()> {
        self.write_opcode(Opcode::BinInt2)?;
        self.writer
            .write_u16::<LittleEndian>(value)
            .map_err(From::from)
    }

    #[inline]
    fn serialize_u32(self, value: u32) -> Result<()> {
        if value < 0x8000_0000 {
            self.write_opcode(Opcode::BinInt)?;
            self.writer
                .write_u32::<LittleEndian>(value)
                .map_err(From::from)
        } else {
            self.write_opcode(Opcode::Long1)?;
            self.writer.write_i8(5)?;
            self.writer.write_u32::<LittleEndian>(value)?;
            // The final byte has to be there, otherwise we'd get the unsigned
            // value interpreted as signed.
            self.writer.write_i8(0).map_err(From::from)
        }
    }

    #[inline]
    fn serialize_u64(self, value: u64) -> Result<()> {
        if value < 0x8000_0000 {
            self.write_opcode(Opcode::BinInt)?;
            self.writer
                .write_u32::<LittleEndian>(value as u32)
                .map_err(From::from)
        } else {
            self.write_opcode(Opcode::Long1)?;
            self.writer.write_i8(9)?;
            self.writer.write_u64::<LittleEndian>(value)?;
            // The final byte has to be there, otherwise we could get the
            // unsigned value interpreted as signed.
            self.writer.write_i8(0).map_err(From::from)
        }
    }

    #[inline]
    fn serialize_f32(self, value: f32) -> Result<()> {
        self.write_opcode(Opcode::BinFloat)?;
        // Yes, this one is big endian.
        self.writer
            .write_f64::<BigEndian>(value.into())
            .map_err(From::from)
    }

    #[inline]
    fn serialize_f64(self, value: f64) -> Result<()> {
        self.write_opcode(Opcode::BinFloat)?;
        self.writer
            .write_f64::<BigEndian>(value)
            .map_err(From::from)
    }

    #[inline]
    fn serialize_char(self, value: char) -> Result<()> {
        let mut string = String::with_capacity(4); // longest utf-8 encoding
        string.push(value);
        self.serialize_str(&string)
    }

    #[inline]
    fn serialize_str(self, value: &str) -> Result<()> {
        self.write_opcode(Opcode::BinUnicode)?;
        self.writer.write_u32::<LittleEndian>(value.len() as u32)?;
        self.writer.write_all(value.as_bytes()).map_err(From::from)
    }

    #[inline]
    fn serialize_bytes(self, value: &[u8]) -> Result<()> {
        if self.options.proto == PickleProto::V3 {
            if value.len() < 256 {
                self.write_opcode(Opcode::ShortBinBytes)?;
                self.writer.write_u8(value.len() as u8)?;
            } else {
                self.write_opcode(Opcode::BinBytes)?;
                self.writer.write_u32::<LittleEndian>(value.len() as u32)?;
            }
            self.writer.write_all(value).map_err(From::from)
        } else {
            // We can't use the BINSTRING opcodes because they depend on the
            // str encoding in Unpickler, which varies between Py2 and Py3.
            // Instead, pickle the bytes as unicode codepoints and then encode
            // them as latin1 on unpickling to get the bytes (Python itself
            // does this trick)
            // TODO: we could keep track of 'codecs\nencode' and 'latin1' in
            // the memo rather than writing them out for each byte string
            self.write_opcode(Opcode::Global)?;
            self.writer.write_all(b"_codecs\nencode\n")?;
            // BINUNICODE needs a utf8-encoded string, but we're pretending ours
            // has a latin1 encoding. Happily, the byte values of an encoded latin1
            // string match their codepoints. So converting to utf8 encoding is
            // as simple as interpreting each byte as a unicode codepoint and
            // then encoding as utf8 - https://stackoverflow.com/a/28175593/2352259
            let utf8_value: String = value.iter().map(|&c| c as char).collect();
            self.serialize_str(&utf8_value)?;
            self.serialize_str("latin1")?;
            self.write_opcode(Opcode::Tuple2)?;
            self.write_opcode(Opcode::Reduce)
        }
    }

    #[inline]
    fn serialize_unit(self) -> Result<()> {
        // Although Python has an empty tuple, we use None here for compatibility
        // with other serialization formats.
        self.write_opcode(Opcode::None)
    }

    #[inline]
    fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
        self.write_opcode(Opcode::None)
    }

    #[inline]
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<()> {
        self.serialize_str(variant)?;
        if self.options.compat_enum_repr {
            self.write_opcode(Opcode::Tuple1)
        } else {
            Ok(())
        }
    }

    #[inline]
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<()> {
        value.serialize(self)
    }

    #[inline]
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<()> {
        if self.options.compat_enum_repr {
            self.serialize_str(variant)?;
            value.serialize(&mut *self)?;
            self.write_opcode(Opcode::Tuple2)
        } else {
            self.write_opcode(Opcode::EmptyDict)?;
            self.serialize_str(variant)?;
            value.serialize(&mut *self)?;
            self.write_opcode(Opcode::SetItem)
        }
    }

    #[inline]
    fn serialize_none(self) -> Result<()> {
        self.serialize_unit()
    }

    #[inline]
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<()> {
        value.serialize(self)
    }

    #[inline]
    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq> {
        self.write_opcode(Opcode::EmptyList)?;
        match len {
            Some(0) => Ok(Compound {
                ser: self,
                state: None,
            }),
            _ => {
                self.write_opcode(Opcode::Mark)?;
                Ok(Compound {
                    ser: self,
                    state: Some(0),
                })
            }
        }
    }

    #[inline]
    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple> {
        if len == 0 {
            self.write_opcode(Opcode::EmptyTuple)?;
            Ok(Compound {
                ser: self,
                state: None,
            })
        } else {
            self.write_opcode(Opcode::Mark)?;
            Ok(Compound {
                ser: self,
                state: Some(0),
            })
        }
    }

    #[inline]
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct> {
        self.serialize_tuple(len)
    }

    #[inline]
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant> {
        if !self.options.compat_enum_repr {
            self.write_opcode(Opcode::EmptyDict)?;
        }
        self.serialize_str(variant)?;
        self.write_opcode(Opcode::EmptyList)?;
        self.write_opcode(Opcode::Mark)?;
        Ok(Compound {
            ser: self,
            state: None,
        })
    }

    #[inline]
    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap> {
        self.write_opcode(Opcode::EmptyDict)?;
        match len {
            Some(0) => Ok(Compound {
                ser: self,
                state: None,
            }),
            _ => {
                self.write_opcode(Opcode::Mark)?;
                Ok(Compound {
                    ser: self,
                    state: Some(0),
                })
            }
        }
    }

    #[inline]
    fn serialize_struct(self, _name: &'static str, len: usize) -> Result<Self::SerializeStruct> {
        self.serialize_map(Some(len))
    }

    #[inline]
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant> {
        if !self.options.compat_enum_repr {
            self.write_opcode(Opcode::EmptyDict)?;
        }
        self.serialize_str(variant)?;
        self.serialize_map(Some(len))
    }
}

fn wrap_write<W: io::Write, F>(mut writer: W, inner: F, options: SerOptions) -> Result<()>
where
    F: FnOnce(&mut Serializer<W>) -> Result<()>,
{
    writer.write_all(&[Opcode::Proto.into()])?;
    if options.proto == PickleProto::V3 {
        writer.write_all(b"\x03")?;
    } else {
        writer.write_all(b"\x02")?;
    }
    let mut ser = Serializer::new(writer, options);
    inner(&mut ser)?;
    let mut writer = ser.into_inner();
    writer.write_all(&[Opcode::Stop.into()]).map_err(From::from)
}

/// Encode the value into a pickle stream.
pub fn value_to_writer<W: io::Write>(
    writer: &mut W,
    value: &Value,
    options: SerOptions,
) -> Result<()> {
    wrap_write(writer, |ser| ser.serialize_value(value), options)
}

/// Encode the specified struct into a `[u8]` writer.
#[inline]
pub fn to_writer<W: io::Write, T: Serialize>(
    writer: &mut W,
    value: &T,
    options: SerOptions,
) -> Result<()> {
    wrap_write(writer, |ser| value.serialize(ser), options)
}

/// Encode the value into a `Vec<u8>` buffer.
#[inline]
pub fn value_to_vec(value: &Value, options: SerOptions) -> Result<Vec<u8>> {
    let mut writer = Vec::with_capacity(128);
    value_to_writer(&mut writer, value, options)?;
    Ok(writer)
}

/// Encode the specified struct into a `Vec<u8>` buffer.
#[inline]
pub fn to_vec<T: Serialize>(value: &T, options: SerOptions) -> Result<Vec<u8>> {
    let mut writer = Vec::with_capacity(128);
    to_writer(&mut writer, value, options)?;
    Ok(writer)
}

impl Serialize for Value {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: ser::Serializer,
    {
        match *self {
            Value::None => serializer.serialize_none(),
            Value::Bool(b) => serializer.serialize_bool(b),
            Value::I64(i) => serializer.serialize_i64(i),
            Value::Int(ref big_int) => {
                let int = big_int.to_i128().ok_or_else(|| {
                    <S::Error as ser::Error>::custom("integer does not fit in i128")
                })?;
                serializer.serialize_i128(int)
            }
            Value::F64(f) => serializer.serialize_f64(f),
            Value::Bytes(ref shared) => serializer.serialize_bytes(shared.inner()),
            Value::String(ref shared) => serializer.serialize_str(shared.inner()),
            Value::Tuple(ref shared) => {
                let inner = shared.inner();
                let mut seq = serializer.serialize_tuple(inner.len())?;
                for item in inner.iter() {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Value::List(ref shared) => {
                let inner = shared.inner();
                let mut seq = serializer.serialize_seq(Some(inner.len()))?;
                for item in inner.iter() {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Value::Set(ref shared) => {
                let inner = shared.inner();
                let mut seq = serializer.serialize_seq(Some(inner.len()))?;
                for item in inner.iter() {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Value::FrozenSet(ref shared) => {
                let inner = shared.inner();
                let mut seq = serializer.serialize_seq(Some(inner.len()))?;
                for item in inner.iter() {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Value::Dict(ref shared) => {
                let inner = shared.inner();
                let mut map = serializer.serialize_map(Some(inner.len()))?;
                for (key, value) in inner.iter() {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
            Value::Object(ref o) => o.inner().__reduce__().state_or_none().serialize(serializer),
            // A recursive back-edge has no finite serialization; emit None
            // rather than following `upgrade()` (which would recurse forever).
            Value::Weak(_) => serializer.serialize_none(),
        }
    }
}

impl Serialize for HashableValue {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: ser::Serializer,
    {
        match *self {
            HashableValue::None => serializer.serialize_none(),
            HashableValue::Bool(b) => serializer.serialize_bool(b),
            HashableValue::I64(i) => serializer.serialize_i64(i),
            HashableValue::Int(ref big_int) => {
                let int = big_int.to_i128().ok_or_else(|| {
                    <S::Error as ser::Error>::custom("integer does not fit in i128")
                })?;
                serializer.serialize_i128(int)
            }
            HashableValue::F64(f) => serializer.serialize_f64(f),
            HashableValue::Bytes(ref shared) => serializer.serialize_bytes(shared.inner()),
            HashableValue::String(ref shared) => serializer.serialize_str(shared.inner()),
            HashableValue::Tuple(ref shared) => {
                let inner = shared.inner();
                let mut seq = serializer.serialize_tuple(inner.len())?;
                for item in inner.iter() {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            // serde has no set type. A tuple keeps the frozenset hashable when
            // it is a dict key or set item; a sequence would decode as a list.
            HashableValue::FrozenSet(ref shared) => {
                let inner = shared.inner();
                let mut seq = serializer.serialize_tuple(inner.len())?;
                for item in inner.iter() {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
        }
    }
}
