//! Unboxed typed values for document block attributes, inline mark attributes,
//! embed payloads, and high-frequency canvas scene properties.
//!
//! Storing common scene geometry (`Transform`, `Size`, `Color`) as inline enum
//! variants eliminates `serde_json` round-trips and heap-allocated hash maps
//! during 60–120fps canvas drags.

/// A typed property or attribute value stored inside the CRDT.
///
/// Maps store `(key, value)` entries in canonical sorted key order with unique
/// keys so snapshots are byte-identical across peers without `BTreeMap`
/// monomorphization or sorting overhead at encode time.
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
	/// 2D affine transform `[a, b, c, d, tx, ty]` — boxed so every `Value`
	/// stays compact (`<= 24 B` on wasm32 / `<= 32 B` on 64-bit).
	Transform(Box<[f64; 6]>),
	/// 2D width/height pair — unboxed for canvas layout.
	Size(f64, f64),
	/// Packed RGBA8 color (`0xRRGGBBAA`) — unboxed for canvas fills and strokes.
	Color(u32),
	/// Ordered sequence of nested values.
	List(Vec<Self>),
	/// Deterministically sorted key-value map with unique keys.
	Map(Vec<(String, Self)>),
}

impl Value {
	/// Construct a [`Value::Transform`] from affine coefficients.
	pub fn transform(matrix: [f64; 6]) -> Self {
		Self::Transform(Box::new(matrix))
	}

	/// Build a canonically ordered [`Value::Map`] from arbitrary `(key, value)`
	/// entries, sorting by key and keeping the last value for duplicate keys.
	///
	/// Already strictly ascending inputs take a zero-allocation fast path.
	pub fn from_map_entries(entries: Vec<(String, Self)>) -> Self {
		if entries.windows(2).all(|pair| pair[0].0 < pair[1].0) {
			return Self::Map(entries);
		}

		let mut order: Vec<usize> = (0..entries.len()).collect();
		crate::sort::sort_unstable_by(&mut order, |&left, &right| {
			entries[left]
				.0
				.cmp(&entries[right].0)
				.then(left.cmp(&right))
		});

		let mut slots: Vec<Option<(String, Self)>> = entries.into_iter().map(Some).collect();
		let mut sorted: Vec<(String, Self)> = Vec::with_capacity(order.len());

		for idx in order {
			let Some((key, value)) = slots[idx].take() else {
				continue;
			};

			if let Some(last) = sorted.last_mut()
				&& last.0 == key
			{
				last.1 = value;
			} else {
				sorted.push((key, value));
			}
		}

		Self::Map(sorted)
	}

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
	pub fn as_transform(&self) -> Option<[f64; 6]> {
		match self {
			Self::Transform(matrix) => Some(**matrix),
			_ => None,
		}
	}

	/// Return as a sorted map slice if this is [`Value::Map`].
	pub fn as_map(&self) -> Option<&[(String, Self)]> {
		match self {
			Self::Map(entries) => Some(entries),
			_ => None,
		}
	}

	/// Look up `key` if this is [`Value::Map`].
	pub fn map_get(&self, key: &str) -> Option<&Self> {
		let Self::Map(entries) = self else {
			return None;
		};

		if entries.len() <= 8 {
			return entries
				.iter()
				.find(|(existing, _)| existing == key)
				.map(|(_, value)| value);
		}

		entries
			.binary_search_by(|(existing, _)| existing.as_str().cmp(key))
			.ok()
			.map(|idx| &entries[idx].1)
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
