//! Decode Python class instances, and map a Python class onto a Rust type.
//!
//! The pickle in `PLAYER` comes from this Python program:
//!
//! ```python
//! import pickle
//!
//! class Point:
//!     def __init__(self, x, y):
//!         self.x = x
//!         self.y = y
//!
//! class Player:
//!     def __init__(self, name, position):
//!         self.name = name
//!         self.position = position
//!         self.inventory = ["sword", "shield"]
//!
//! data = pickle.dumps(Player("ada", Point(1.5, -2.0)), protocol=2)
//! ```
//!
//! Usage: cargo run --example custom_objects

use std::any::Any;
use std::cmp::Ordering;
use std::error;
use std::fmt;
use std::rc::Rc;

use pickled::DeOptions;
use pickled::Dict;
use pickled::Error;
use pickled::ErrorCode;
use pickled::HashableValue;
use pickled::ObjectConstructionInfo;
use pickled::ObjectFactory;
use pickled::PickleObject;
use pickled::ReduceResult;
use pickled::Value;
use pickled::object::DictObject;
use serde_derive::Deserialize;

const PLAYER: &[u8] = b"\x80\x02c__main__\nPlayer\nq\x00)\x81q\x01}q\x02(X\x04\x00\x00\x00nameq\x03\
X\x03\x00\x00\x00adaq\x04X\x08\x00\x00\x00positionq\x05c__main__\nPoint\nq\x06)\x81q\x07}q\x08(\
X\x01\x00\x00\x00xq\x09G?\xf8\x00\x00\x00\x00\x00\x00X\x01\x00\x00\x00yq\x0aG\xc0\x00\x00\x00\x00\
\x00\x00\x00ubX\x09\x00\x00\x00inventoryq\x0b]q\x0c(X\x05\x00\x00\x00swordq\x0dX\x06\x00\x00\x00\
shieldq\x0eeub.";

fn key(name: &str) -> HashableValue {
    HashableValue::String(name.to_owned().into())
}

/// Every instance decodes as a `DictObject` holding its module, class name
/// and attributes.
fn decode_as_dict_objects() -> Result<(), Box<dyn error::Error>> {
    let value = pickled::value_from_slice(PLAYER, DeOptions::new())?;
    let player = value.object_ref().ok_or("expected an object")?.inner();
    let (module, class) = player.class_info();
    println!("{module}.{class}");

    let player = player
        .as_any()
        .downcast_ref::<DictObject>()
        .ok_or("expected a DictObject")?;
    for (name, attribute) in player.state().iter() {
        println!("  {name} = {attribute}");
    }
    Ok(())
}

/// `__main__.Point` mapped onto a Rust type.
#[derive(Clone, Debug, Default)]
struct Point {
    x: f64,
    y: f64,
}

fn coordinate(state: &Dict, name: &str) -> pickled::Result<f64> {
    match state.get(&key(name)) {
        Some(Value::F64(value)) => Ok(*value),
        Some(Value::I64(value)) => Ok(*value as f64),
        _ => Err(Error::Syntax(ErrorCode::InvalidValue(format!(
            "Point.{name} is not a number"
        )))),
    }
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Point({}, {})", self.x, self.y)
    }
}

impl PickleObject for Point {
    /// Receives the instance's `__dict__`, as Python's own unpickler would.
    fn __setstate__(&mut self, state: Value) -> pickled::Result<()> {
        let Value::Dict(state) = state else {
            return Err(Error::Syntax(ErrorCode::InvalidValue(
                "Point state is not a dict".into(),
            )));
        };
        let state = state.inner();
        self.x = coordinate(&state, "x")?;
        self.y = coordinate(&state, "y")?;
        Ok(())
    }

    fn class_info(&self) -> (&str, &str) {
        ("__main__", "Point")
    }

    /// Describes how to pickle the object again: create it with no
    /// arguments, then restore this state.
    fn __reduce__(&self) -> ReduceResult {
        let state: Dict = [
            (key("x"), Value::F64(self.x)),
            (key("y"), Value::F64(self.y)),
        ]
        .into_iter()
        .collect();
        ReduceResult {
            module: "__main__".into(),
            class: "Point".into(),
            args: Value::Tuple(Vec::new().into()),
            state: Some(Value::Dict(state.into())),
            list_items: None,
            dict_items: None,
        }
    }

    fn eq_dyn(&self, other: &dyn PickleObject) -> bool {
        other
            .as_any()
            .downcast_ref::<Point>()
            .is_some_and(|other| self.x == other.x && self.y == other.y)
    }

    fn cmp_dyn(&self, other: &dyn PickleObject) -> Ordering {
        match other.as_any().downcast_ref::<Point>() {
            Some(other) => self
                .x
                .total_cmp(&other.x)
                .then(self.y.total_cmp(&other.y)),
            None => self.class_info().cmp(&other.class_info()),
        }
    }

    fn clone_dyn(&self) -> Box<dyn PickleObject> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// An object factory picks the Rust type for each class. Returning `None`
/// keeps the default `DictObject`, so `Player` stays one here.
fn decode_with_custom_types() -> Result<(), Box<dyn error::Error>> {
    let factory: ObjectFactory = Rc::new(|info: ObjectConstructionInfo<'_>| {
        match (info.module, info.class) {
            ("__main__", "Point") => Some(Box::new(Point::default()) as Box<dyn PickleObject>),
            _ => None,
        }
    });
    let value = pickled::value_from_slice(PLAYER, DeOptions::new().object_factory(factory))?;

    let player = value.object_ref().ok_or("expected an object")?.inner();
    let player = player
        .as_any()
        .downcast_ref::<DictObject>()
        .ok_or("expected a DictObject")?;
    let position = player
        .get(&key("position"))
        .and_then(Value::object_ref)
        .ok_or("expected a position object")?
        .inner();
    let position = position
        .as_any()
        .downcast_ref::<Point>()
        .ok_or("expected a Point")?;
    println!("position: {position}");

    // `__reduce__` makes the value picklable again; Python can load the result
    // with the classes above defined.
    let bytes = pickled::value_to_vec(&value, Default::default())?;
    println!("pickled again: {} bytes", bytes.len());
    Ok(())
}

#[derive(Debug, Deserialize)]
struct PlayerData {
    name: String,
    position: PointData,
    inventory: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PointData {
    x: f64,
    y: f64,
}

/// With serde, an instance deserializes as its attributes, so plain derived
/// structs are enough when you only need the data.
fn decode_with_serde() -> Result<(), Box<dyn error::Error>> {
    let player: PlayerData = pickled::from_slice(PLAYER, DeOptions::new())?;
    println!(
        "{} at ({}, {}) carrying {:?}",
        player.name, player.position.x, player.position.y, player.inventory
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn error::Error>> {
    println!("Default objects:");
    decode_as_dict_objects()?;
    println!("\nCustom types:");
    decode_with_custom_types()?;
    println!("\nSerde:");
    decode_with_serde()?;
    Ok(())
}
