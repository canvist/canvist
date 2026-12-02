//! Unboxed typed values for document block attributes, inline mark attributes,
//! embed payloads, and high-frequency canvas scene properties.
//!
//! Storing common scene geometry (`Transform`, `Size`, `Color`) as inline enum
//! variants eliminates `serde_json` round-trips and heap-allocated hash maps
//! during 60–120fps canvas drags.

use std::collections::BTreeMap;

/// A typed property or attribute value stored inside the CRDT.
///
/// Maps use [`BTreeMap`] so snapshots are canonically ordered and byte-identical
/// across peers without sorting overhead at encode time.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
	/// Absent or explicit null value.
	#[default]
	Null,
	/// Boolean flag.
	Bool(bool),
	/// Signed 64-bit integer.
	Int(i64),
	/// IEEE-754 double-precision float.
	Float(f64),
	/// UTF-8 string.
	Str(String),
	/// Opaque binary payload (images, vector paths, custom blobs).
	Bytes(Vec<u8>),
	/// 2D affine transform `[a, b, c, d, tx, ty]` — unboxed for canvas drags.
	Transform([f64; 6]),
	/// 2D width/height pair — unboxed for canvas layout.
	Size(f64, f64),
	/// Packed RGBA8 color (`0xRRGGBBAA`) — unboxed for canvas fills and strokes.
	Color(u32),
	/// Ordered sequence of nested values.
	List(Vec<Self>),
	/// Deterministically ordered key-value map.
	Map(BTreeMap<String, Self>),
}

impl Value {
	/// Whether this value is [`Value::Null`].
	pub const fn is_null(&self) -> bool {
		matches!(self, Self::Null)
	}

	/// Return as a string slice if this is [`Value::Str`].
	pub fn as_str(&self) -> Option<&str> {
		match self {
			Self::Str(text) => Some(text),
			_ => None,
		}
	}

	/// Return as an `i64` if this is [`Value::Int`].
	pub const fn as_int(&self) -> Option<i64> {
		match self {
			Self::Int(number) => Some(*number),
			_ => None,
		}
	}

	/// Return as an `f64` if this is [`Value::Float`] or [`Value::Int`].
	pub const fn as_float(&self) -> Option<f64> {
		match self {
			Self::Float(number) => Some(*number),
			Self::Int(number) => Some(*number as f64),
			_ => None,
		}
	}

	/// Return as a boolean if this is [`Value::Bool`].
	pub const fn as_bool(&self) -> Option<bool> {
		match self {
			Self::Bool(flag) => Some(*flag),
			_ => None,
		}
	}

	/// Return as a 2D affine transform if this is [`Value::Transform`].
	pub const fn as_transform(&self) -> Option<[f64; 6]> {
		match self {
			Self::Transform(matrix) => Some(*matrix),
			_ => None,
		}
	}

	/// Return as a map reference if this is [`Value::Map`].
	pub const fn as_map(&self) -> Option<&BTreeMap<String, Self>> {
		match self {
			Self::Map(entries) => Some(entries),
			_ => None,
		}
	}

	/// Exact bitwise equality (treating identical `NaN` bit patterns as equal
	/// so convergence assertions are deterministic).
	pub fn exact_eq(&self, other: &Self) -> bool {
		match (self, other) {
			(Self::Null, Self::Null) => true,
			(Self::Bool(left), Self::Bool(right)) => left == right,
			(Self::Int(left), Self::Int(right)) => left == right,
			(Self::Float(left), Self::Float(right)) => left.to_bits() == right.to_bits(),
			(Self::Str(left), Self::Str(right)) => left == right,
			(Self::Bytes(left), Self::Bytes(right)) => left == right,
			(Self::Transform(left), Self::Transform(right)) => {
				left.iter()
					.zip(right.iter())
					.all(|(lhs, rhs)| lhs.to_bits() == rhs.to_bits())
			}
			(Self::Size(lw, lh), Self::Size(rw, rh)) => {
				lw.to_bits() == rw.to_bits() && lh.to_bits() == rh.to_bits()
			}
			(Self::Color(left), Self::Color(right)) => left == right,
			(Self::List(left), Self::List(right)) => {
				left.len() == right.len()
					&& left
						.iter()
						.zip(right.iter())
						.all(|(lhs, rhs)| lhs.exact_eq(rhs))
			}
			(Self::Map(left), Self::Map(right)) => {
				left.len() == right.len()
					&& left
						.iter()
						.zip(right.iter())
						.all(|((lk, lv), (rk, rv))| lk == rk && lv.exact_eq(rv))
			}
			_ => false,
		}
	}
}

impl From<bool> for Value {
	fn from(value: bool) -> Self {
		Self::Bool(value)
	}
}

impl From<i64> for Value {
	fn from(value: i64) -> Self {
		Self::Int(value)
	}
}

impl From<f64> for Value {
	fn from(value: f64) -> Self {
		Self::Float(value)
	}
}

impl From<String> for Value {
	fn from(value: String) -> Self {
		Self::Str(value)
	}
}

impl From<&str> for Value {
	fn from(value: &str) -> Self {
		Self::Str(value.to_owned())
	}
}
