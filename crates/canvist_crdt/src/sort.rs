//! Compact sorting helpers that delegate to `std` on native targets and use a
//! tiny in-place heapsort on `wasm32` to avoid `driftsort`/`quicksort`
//! monomorphization bloat in WebAssembly bundles.
//!
//! [`sort_unstable_by_compact`] runs the same in-place heapsort on every
//! target: use it for element types that only a cold path sorts, so the
//! standard library's sort is not instantiated for them in a native binary
//! (snapshot intake is the current user).

use std::cmp::Ordering;

/// Sort `slice` in ascending order without preserving equal-element order.
pub fn sort_unstable<T: Ord>(slice: &mut [T]) {
	#[cfg(not(target_arch = "wasm32"))]
	slice.sort_unstable();

	#[cfg(target_arch = "wasm32")]
	heapsort_by(slice, &mut Ord::cmp);
}

/// Sort `slice` using `compare` without preserving equal-element order.
pub fn sort_unstable_by<T, F>(slice: &mut [T], compare: F)
where
	F: FnMut(&T, &T) -> Ordering,
{
	#[cfg(not(target_arch = "wasm32"))]
	slice.sort_unstable_by(compare);

	#[cfg(target_arch = "wasm32")]
	{
		let mut compare = compare;
		heapsort_by(slice, &mut compare);
	}
}

/// Sort `slice` by an extracted key without preserving equal-element order.
pub fn sort_unstable_by_key<T, K, F>(slice: &mut [T], key: F)
where
	K: Ord,
	F: FnMut(&T) -> K,
{
	#[cfg(not(target_arch = "wasm32"))]
	slice.sort_unstable_by_key(key);

	#[cfg(target_arch = "wasm32")]
	{
		let mut key = key;
		heapsort_by(slice, &mut |left, right| key(left).cmp(&key(right)));
	}
}

/// Sort `slice` with the compact in-place heapsort on every target, without
/// preserving equal-element order.
///
/// For element types that only a cold path sorts: routing them through the
/// standard library's sort would instantiate its `driftsort`/`quicksort`
/// machinery for them in a native binary. Snapshot intake
/// (`sort_and_dedup_last`) uses this so a rarely-disordered cold path never
/// pays for those monomorphizations.
pub fn sort_unstable_by_compact<T, F>(slice: &mut [T], compare: F)
where
	F: FnMut(&T, &T) -> Ordering,
{
	let mut compare = compare;
	heapsort_by(slice, &mut compare);
}

fn heapsort_by<T>(slice: &mut [T], compare: &mut dyn FnMut(&T, &T) -> Ordering) {
	let len = slice.len();

	if len < 2 {
		return;
	}

	for start in (0..len / 2).rev() {
		sift_down(slice, start, len, compare);
	}

	for end in (1..len).rev() {
		slice.swap(0, end);
		sift_down(slice, 0, end, compare);
	}
}

/// Restore the max-heap invariant below `root` within `slice[..end]`.
///
/// Kept iterative with a type-erased comparator so `wasm32` bundles emit a
/// single small loop per element type instead of full `driftsort` trees.
fn sift_down<T>(
	slice: &mut [T],
	mut root: usize,
	end: usize,
	compare: &mut dyn FnMut(&T, &T) -> Ordering,
) {
	loop {
		let left = root * 2 + 1;

		if left >= end {
			break;
		}

		let right = left + 1;
		let largest = if right < end && compare(&slice[left], &slice[right]) == Ordering::Less {
			right
		} else {
			left
		};

		if compare(&slice[root], &slice[largest]) != Ordering::Less {
			break;
		}

		slice.swap(root, largest);
		root = largest;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const SAMPLE_COUNT: usize = 513;
	const LCG_MUL: u64 = 6_364_136_223_846_793_005;
	const LCG_SHIFT: u32 = 48;
	const VALUE_MOD: u16 = 128;

	#[test]
	fn heapsort_matches_std_across_edge_cases_and_permutations() {
		for case in [
			vec![],
			vec![1],
			vec![2, 1],
			vec![1, 2, 3, 4, 5],
			vec![5, 4, 3, 2, 1],
			vec![3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5],
		] {
			let mut expected = case.clone();
			expected.sort_unstable();

			let mut actual = case;
			heapsort_by(&mut actual, &mut Ord::cmp);
			assert_eq!(actual, expected);
		}

		// Deterministic pseudo-random vector with duplicates.
		let mut state = 0x1234_5678_9abc_def0_u64;
		let mut data = Vec::with_capacity(SAMPLE_COUNT);

		for _ in 0..SAMPLE_COUNT {
			state = state.wrapping_mul(LCG_MUL).wrapping_add(1);
			data.push((state >> LCG_SHIFT) as u16 % VALUE_MOD);
		}

		let mut expected = data.clone();
		expected.sort_unstable();

		heapsort_by(&mut data, &mut Ord::cmp);
		assert_eq!(data, expected);
	}

	#[test]
	fn public_sort_wrappers_sort_correctly() {
		let mut nums = vec![9, 1, 5, 2, 8, 3];
		sort_unstable(&mut nums);
		assert_eq!(nums, vec![1, 2, 3, 5, 8, 9]);

		let mut pairs = vec![(3, "c"), (1, "a"), (2, "b")];
		sort_unstable_by_key(&mut pairs, |&(key, _)| key);
		assert_eq!(pairs, vec![(1, "a"), (2, "b"), (3, "c")]);

		sort_unstable_by(&mut pairs, |left, right| right.0.cmp(&left.0));
		assert_eq!(pairs, vec![(3, "c"), (2, "b"), (1, "a")]);
	}
}
