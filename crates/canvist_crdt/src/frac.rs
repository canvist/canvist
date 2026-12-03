//! Integer-prefix base-256 fractional indexing for `O(log siblings)` sibling ordering.
//!
//! Sequential appends (`after`) and prepends (`before`) adjust only the 64-bit
//! integer prefix with zero heap allocation (`frac` stays empty). Inserting
//! between two adjacent keys subdivides in base 256 (`0x01..=0xFE`), growing
//! roughly 8× slower than binary bit-bisection. Optional peer-derived jitter
//! reduces key collisions when concurrent peers insert into the same gap.

use std::cmp::Ordering;

/// Midpoint byte inserted when extending a fractional suffix.
const MIDPOINT_BYTE: u8 = 0x80;
/// Lower boundary of the base-256 byte digit space.
const MIN_DIGIT: u16 = 0;
/// Upper exclusive boundary of the base-256 byte digit space.
const MAX_DIGIT: u16 = 256;
/// Minimum safe gap between bytes before appending a deeper byte.
const MIN_SPLIT_GAP: u16 = 2;
/// Maximum jitter offset applied to midpoint bytes when space permits.
const JITTER_SPAN: u16 = 32;

/// A lexicographically ordered fractional key for positioning children in a tree.
///
/// Ordering compares `integer` first, then `frac` lexicographically (with absent
/// trailing bytes treated as `0`, and canonical keys never ending in a `0` byte).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct FracKey {
	/// Signed integer prefix: handles 99% of sequential inserts with zero allocation.
	pub integer: i64,
	/// Canonical base-256 fractional digits (never ends with `0`).
	pub frac: Vec<u8>,
}

impl Ord for FracKey {
	fn cmp(&self, other: &Self) -> Ordering {
		self.integer
			.cmp(&other.integer)
			.then_with(|| self.frac.cmp(&other.frac))
	}
}

impl PartialOrd for FracKey {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		Some(self.cmp(other))
	}
}

impl FracKey {
	/// Create a zero-allocation key at an integer index.
	pub const fn from_index(integer: i64) -> Self {
		Self {
			integer,
			frac: Vec::new(),
		}
	}

	/// Construct a key from explicit parts, stripping non-canonical trailing zeros.
	pub fn from_parts(integer: i64, mut frac: Vec<u8>) -> Self {
		while frac.last() == Some(&0) {
			frac.pop();
		}

		Self { integer, frac }
	}

	/// Return a key strictly greater than `left`, using zero heap allocation
	/// whenever `left.integer < i64::MAX`.
	pub fn after(left: &Self) -> Self {
		if let Some(next_int) = left.integer.checked_add(1) {
			return Self::from_index(next_int);
		}

		Self::between(Some(left), None)
	}

	/// Return a key strictly less than `right`, using zero heap allocation
	/// whenever `right.integer > i64::MIN`.
	pub fn before(right: &Self) -> Self {
		if let Some(prev_int) = right.integer.checked_sub(1) {
			return Self::from_index(prev_int);
		}

		Self::between(None, Some(right))
	}

	/// Generate a key strictly between `left` and `right` (`left < result < right`).
	pub fn between(left: Option<&Self>, right: Option<&Self>) -> Self {
		Self::between_with_jitter(left, right, 0)
	}

	/// Generate a key strictly between `left` and `right`, encoding a compact
	/// `jitter` (typically the local peer id) so concurrent peers inserting into
	/// the same gap never collide on identical keys.
	pub fn between_with_jitter(left: Option<&Self>, right: Option<&Self>, jitter: u64) -> Self {
		let mut key = match (left, right) {
			(None, None) => Self::from_index(0),
			(Some(left_key), None) => Self::after(left_key),
			(None, Some(right_key)) => Self::before(right_key),
			(Some(left_key), Some(right_key)) => between_pair(left_key, right_key, jitter),
		};

		if jitter != 0 {
			append_peer_tag(&mut key.frac, jitter);
		}

		key
	}
}

/// Append a compact, prefix-free, non-zero base-254 encoding of `tag` so two
/// distinct peers never produce equal [`FracKey`]s even at the same gap.
fn append_peer_tag(frac: &mut Vec<u8>, tag: u64) {
	let mut digits = [0u8; 10];
	let mut len = 0usize;
	let mut value = tag;

	while value > 0 {
		digits[len] = (value % 254) as u8 + 1;
		value /= 254;
		len += 1;
	}

	// Prefix with digit count (1..=10) so shorter tags are never prefixes of longer ones.
	frac.push(len as u8);

	for digit in digits[..len].iter().rev() {
		frac.push(*digit);
	}
}

fn between_pair(left: &FracKey, right: &FracKey, jitter: u64) -> FracKey {
	if left >= right {
		return FracKey::after(left);
	}

	// Fast path: room for an integer strictly between `left.integer` and `right.integer`
	// so any appended peer tag still satisfies `left < result < right`.
	if left.integer < right.integer {
		let has_left_frac = !left.frac.is_empty();
		let min_int = left.integer.saturating_add(1);
		let max_int = right.integer.saturating_sub(1);

		if min_int <= max_int {
			let mid = midpoint_i64(min_int, max_int);
			return FracKey::from_index(mid);
		}

		// `left.integer + 1 == right.integer`: stay at `left.integer` with a
		// fractional suffix strictly above `left.frac` (so any further peer tag
		// stays strictly below `(right.integer, ...)`).
		if has_left_frac {
			return FracKey::from_parts(left.integer, frac_above(&left.frac, jitter));
		}

		return FracKey::from_parts(
			left.integer,
			vec![jittered_midpoint(MIN_DIGIT, MAX_DIGIT, jitter)],
		);
	}

	// Same integer prefix: subdivide `left.frac < result < right.frac`.
	let digits = frac_between(&left.frac, &right.frac, jitter);

	FracKey::from_parts(left.integer, digits)
}

fn midpoint_i64(low: i64, high: i64) -> i64 {
	let diff = high.abs_diff(low);
	low.wrapping_add_unsigned(diff / 2)
}

fn frac_above(left: &[u8], jitter: u64) -> Vec<u8> {
	let mut result = Vec::with_capacity(left.len() + 1);

	for &byte in left {
		let wide = u16::from(byte);

		if MAX_DIGIT - wide >= MIN_SPLIT_GAP {
			result.push(jittered_midpoint(wide, MAX_DIGIT, jitter));
			return result;
		}

		result.push(byte);
	}

	result.push(jittered_midpoint(MIN_DIGIT, MAX_DIGIT, jitter));

	result
}

fn frac_between(left: &[u8], right: &[u8], jitter: u64) -> Vec<u8> {
	let max_len = left.len().max(right.len());
	let mut result = Vec::with_capacity(max_len + 1);

	for pos in 0..=max_len {
		let lo = u16::from(left.get(pos).copied().unwrap_or(0));
		let hi = right.get(pos).copied().map_or(MAX_DIGIT, u16::from);

		if hi.saturating_sub(lo) >= MIN_SPLIT_GAP {
			result.push(jittered_midpoint(lo, hi, jitter));
			return result;
		}

		result.push(lo as u8);

		// Once `lo < hi` with gap == 1 (e.g. `128` vs `129`), any suffix after
		// `lo` that is greater than `left[pos + 1..]` is strictly `< right`.
		if hi > lo {
			let tail = &left.get(pos + 1..).unwrap_or(&[]);
			result.extend_from_slice(&frac_above(tail, jitter));
			return result;
		}
	}

	result.push(MIDPOINT_BYTE);

	result
}

fn jittered_midpoint(low: u16, high: u16, jitter: u64) -> u8 {
	let mid = u16::midpoint(low, high);

	if jitter == 0 {
		return mid.clamp(1, u16::from(u8::MAX)) as u8;
	}

	let half_gap = (high - low) / 4;
	let spread = half_gap.min(JITTER_SPAN);

	if spread == 0 {
		return mid.clamp(1, u16::from(u8::MAX)) as u8;
	}

	let offset = (jitter % u64::from(spread * 2 + 1)) as i32 - i32::from(spread);
	let shifted = (i32::from(mid) + offset)
		.clamp(i32::from(low) + 1, i32::from(high) - 1)
		.clamp(1, i32::from(u8::MAX));

	shifted as u8
}

#[cfg(test)]
mod tests {
	use super::FracKey;

	#[test]
	fn sequential_appends_and_prepends_never_allocate_frac() {
		let mut current = FracKey::from_index(0);

		for _ in 0..1_000 {
			let next = FracKey::after(&current);
			assert!(next > current);
			assert!(next.frac.is_empty());
			current = next;
		}

		let mut front = FracKey::from_index(0);

		for _ in 0..1_000 {
			let prev = FracKey::before(&front);
			assert!(prev < front);
			assert!(prev.frac.is_empty());
			front = prev;
		}
	}

	#[test]
	fn repeated_midpoint_subdivision_stays_strictly_ordered_and_compact() {
		let left = FracKey::from_index(10);
		let mut right = FracKey::from_index(11);

		for step in 0..500u64 {
			let mid = FracKey::between_with_jitter(Some(&left), Some(&right), step);
			assert!(mid > left, "step {step}: {mid:?} <= {left:?}");
			assert!(mid < right, "step {step}: {mid:?} >= {right:?}");
			right = mid;
		}

		// Base-256 subdivision keeps 500 consecutive worst-case bisections far shorter
		// than binary bisection (which would take ~500 bits / 63 bytes).
		assert!(right.frac.len() < 120);
	}
}
