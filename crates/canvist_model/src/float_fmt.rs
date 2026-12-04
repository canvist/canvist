//! Compact table-free finite `f64` formatting and parsing for WebAssembly.
//!
//! Avoids pulling `zmij`, `core::fmt::float`, and `core::num::dec2flt`
//! (~25 KB of incompressible power-of-five tables) into browser builds.

const MAX_EXACT_INT_F64: f64 = 9_007_199_254_740_992.0;
const MAX_SIG_DIGITS: u32 = 19;
const MAX_FRAC_DIGITS: usize = 15;
const FIXED_MIN: f64 = 1e-4;
const FIXED_MAX: f64 = 1e15;
const SCIENTIFIC_STEP: f64 = 1e16;
const SCIENTIFIC_STEP_EXP: i32 = 16;
const TEN: f64 = 10.0;
const DECIMAL_BASE: u64 = 10;
const DECIMAL_BASE_I32: i32 = 10;

/// Format a finite `f64` into `out` without pulling float formatting tables
/// into WebAssembly builds.
///
/// When `require_decimal` is `true`, integer-valued floats include `.0` so JSON
/// parsers preserve their float type.
pub fn write_finite_f64(value: f64, require_decimal: bool, out: &mut String) {
	use std::fmt::Write as _;

	if !value.is_finite() {
		out.push_str("null");

		return;
	}

	if value == 0.0 {
		write_zero(value.is_sign_negative(), require_decimal, out);

		return;
	}

	let abs = value.abs();

	if value.is_sign_negative() {
		out.push('-');
	}

	if abs.fract() == 0.0 && abs < MAX_EXACT_INT_F64 {
		let _ = write!(out, "{}", abs as u64);

		if require_decimal {
			out.push_str(".0");
		}

		return;
	}

	if (FIXED_MIN..FIXED_MAX).contains(&abs) {
		write_fixed_decimal(abs, require_decimal, out);

		return;
	}

	let (mantissa, exp) = normalize_scientific(abs);
	write_fixed_decimal(mantissa, require_decimal, out);
	let _ = write!(out, "e{exp}");
}

fn write_zero(negative: bool, require_decimal: bool, out: &mut String) {
	if require_decimal && negative {
		out.push('-');
	}

	out.push_str(if require_decimal { "0.0" } else { "0" });
}

fn normalize_scientific(mut mantissa: f64) -> (f64, i32) {
	let mut exp: i32 = 0;

	while mantissa >= SCIENTIFIC_STEP {
		mantissa /= SCIENTIFIC_STEP;
		exp += SCIENTIFIC_STEP_EXP;
	}

	while mantissa >= TEN {
		mantissa /= TEN;
		exp += 1;
	}

	let inv_step = 1.0 / SCIENTIFIC_STEP;

	while mantissa < inv_step {
		mantissa *= SCIENTIFIC_STEP;
		exp -= SCIENTIFIC_STEP_EXP;
	}

	while mantissa < 1.0 {
		mantissa *= TEN;
		exp -= 1;
	}

	(mantissa, exp)
}

fn shortest_decimal_repr(abs: f64, max_frac: usize) -> (usize, u64, u64) {
	let mut factor = 1.0;
	let mut scale = 1u64;

	for prec in 1..=max_frac {
		factor *= TEN;
		scale *= DECIMAL_BASE;
		let scaled = (abs * factor).round() as u64;

		if (scaled as f64 / factor).to_bits() == abs.to_bits() {
			return (prec, scaled, scale);
		}
	}

	(max_frac, (abs * factor).round() as u64, scale)
}

fn write_fixed_decimal(abs: f64, require_decimal: bool, out: &mut String) {
	use std::fmt::Write as _;

	let int_part = abs.trunc() as u64;
	let int_digits = if int_part == 0 {
		0
	} else {
		int_part.ilog10() as usize + 1
	};
	let max_frac = MAX_FRAC_DIGITS.saturating_sub(int_digits).max(1);
	let (chosen_prec, chosen_scaled, scale) = shortest_decimal_repr(abs, max_frac);
	let whole = chosen_scaled / scale;
	let frac = chosen_scaled % scale;

	let _ = write!(out, "{whole}");

	if frac == 0 {
		if require_decimal {
			out.push_str(".0");
		}

		return;
	}

	write_fraction_digits(frac, chosen_prec, out);
}

fn write_fraction_digits(mut frac: u64, prec: usize, out: &mut String) {
	const MAX_DIGITS_BUF: usize = MAX_FRAC_DIGITS + 1;

	out.push('.');
	let mut digits = [b'0'; MAX_DIGITS_BUF];

	for slot in digits[..prec].iter_mut().rev() {
		*slot = b'0' + (frac % DECIMAL_BASE) as u8;
		frac /= DECIMAL_BASE;
	}

	let mut end = prec;

	while end > 1 && digits[end - 1] == b'0' {
		end -= 1;
	}

	for &digit in &digits[..end] {
		out.push(char::from(digit));
	}
}

fn consume_sign(bytes: &[u8], pos: &mut usize) -> bool {
	match bytes.get(*pos) {
		Some(b'-') => {
			*pos += 1;

			true
		}
		Some(b'+') => {
			*pos += 1;

			false
		}
		_ => false,
	}
}

struct DecimalParts {
	mantissa: u64,
	sig_digits: u32,
	exp10: i32,
	any_digit: bool,
}

impl DecimalParts {
	fn consume_digits(&mut self, bytes: &[u8], pos: &mut usize, fractional: bool) {
		while let Some(&b) = bytes.get(*pos) {
			if !b.is_ascii_digit() {
				break;
			}

			self.any_digit = true;
			self.push_digit(u64::from(b - b'0'), fractional);
			*pos += 1;
		}
	}

	/// Accumulate up to `MAX_SIG_DIGITS` significant digits while tracking
	/// decimal exponent adjustments for trailing integer or fractional digits.
	fn push_digit(&mut self, digit: u64, fractional: bool) {
		if self.sig_digits < MAX_SIG_DIGITS {
			if self.mantissa != 0 || digit != 0 {
				self.mantissa = self.mantissa * DECIMAL_BASE + digit;
				self.sig_digits += 1;
			}

			if fractional {
				self.exp10 = self.exp10.saturating_sub(1);
			}
		} else if !fractional {
			self.exp10 = self.exp10.saturating_add(1);
		}
	}
}

/// Parse an optional signed `e`/`E` decimal exponent, returning `None` if an
/// exponent marker is not followed by at least one digit.
fn consume_exponent(bytes: &[u8], pos: &mut usize) -> Option<i32> {
	if !matches!(bytes.get(*pos), Some(b'e' | b'E')) {
		return Some(0);
	}

	*pos += 1;
	let neg = consume_sign(bytes, pos);
	let mut any_digit = false;
	let mut parsed: i32 = 0;

	while let Some(&b) = bytes.get(*pos) {
		if !b.is_ascii_digit() {
			break;
		}

		any_digit = true;
		parsed = parsed
			.saturating_mul(DECIMAL_BASE_I32)
			.saturating_add(i32::from(b - b'0'));
		*pos += 1;
	}

	if !any_digit {
		return None;
	}

	Some(if neg { -parsed } else { parsed })
}

/// Compute `10^exp` by repeated squaring without storing a power-of-ten table.
fn pow10_u32(mut exp: u32) -> f64 {
	let mut result = 1.0;
	let mut base = TEN;

	while exp > 0 {
		if exp & 1 != 0 {
			result *= base;
		}

		exp >>= 1;

		if exp > 0 {
			base *= base;
		}
	}

	result
}

#[cfg(test)]
use std::cell::Cell;

// Chunk iterations of the scaling loop on the current thread, counted so
// tests can assert the work of a parse stays bounded instead of measuring
// wall-clock time.
#[cfg(test)]
thread_local! {
	static SCALE_LOOP_ITERATIONS: Cell<usize> = const { Cell::new(0) };
}

/// Scale `value` by `10^exp10` in exact-f64 chunks.
fn scale_by_pow10(mut value: f64, exp10: i32) -> f64 {
	const MAX_EXACT_EXP: u32 = 22;

	let mut rem = exp10.unsigned_abs();
	let chunk = pow10_u32(MAX_EXACT_EXP);

	if exp10 > 0 {
		while rem > MAX_EXACT_EXP {
			#[cfg(test)]
			SCALE_LOOP_ITERATIONS.with(|count| count.set(count.get() + 1));

			value *= chunk;

			// Once infinite, the remaining chunks cannot change the result.
			if value.is_infinite() {
				break;
			}

			rem -= MAX_EXACT_EXP;
		}

		return value * pow10_u32(rem);
	}

	if exp10 < 0 {
		while rem > MAX_EXACT_EXP {
			#[cfg(test)]
			SCALE_LOOP_ITERATIONS.with(|count| count.set(count.get() + 1));

			value /= chunk;

			// Once zero, the remaining chunks cannot change the result.
			if value == 0.0 {
				break;
			}

			rem -= MAX_EXACT_EXP;
		}

		return value / pow10_u32(rem);
	}

	value
}

/// Parse a finite decimal floating-point number without pulling
/// `core::num::dec2flt` (~9.5 KB of power-of-five tables) into WebAssembly.
#[must_use]
pub fn parse_finite_f64(input: &str) -> Option<f64> {
	let bytes = input.as_bytes();
	let mut pos = 0;
	let negative = consume_sign(bytes, &mut pos);
	let mut parts = DecimalParts {
		mantissa: 0,
		sig_digits: 0,
		exp10: 0,
		any_digit: false,
	};

	parts.consume_digits(bytes, &mut pos, false);

	if bytes.get(pos) == Some(&b'.') {
		pos += 1;
		parts.consume_digits(bytes, &mut pos, true);
	}

	let exp_delta = consume_exponent(bytes, &mut pos)?;

	if !parts.any_digit || pos != bytes.len() {
		return None;
	}

	if parts.mantissa == 0 {
		return Some(if negative { -0.0 } else { 0.0 });
	}

	let value = scale_by_pow10(parts.mantissa as f64, parts.exp10.saturating_add(exp_delta));

	value
		.is_finite()
		.then_some(if negative { -value } else { value })
}

#[cfg(test)]
mod parse_scaling_tests {
	use std::cell::Cell;

	use super::SCALE_LOOP_ITERATIONS;
	use super::parse_finite_f64;

	/// The loop reaches an absorbing value (`inf` rising, `0` falling) within
	/// 15 chunks for any mantissa the parser accepts, so a small constant
	/// bounds the work whatever exponent the text declares.
	const MAX_BOUND_ITERATIONS: usize = 20;

	/// Reads and resets the scaling counter so a measurement covers exactly
	/// one parse.
	fn take_iterations() -> usize {
		SCALE_LOOP_ITERATIONS.with(Cell::take)
	}

	#[test]
	fn scaling_iterations_bounded_for_extreme_exponents() {
		assert_eq!(parse_finite_f64("1e2147483647"), None);
		let iterations = take_iterations();
		assert!(
			iterations <= MAX_BOUND_ITERATIONS,
			"largest positive exponent took {iterations} iterations"
		);

		assert_eq!(parse_finite_f64("1e-2147483647"), Some(0.0));
		let iterations = take_iterations();
		assert!(
			iterations <= MAX_BOUND_ITERATIONS,
			"smallest negative exponent took {iterations} iterations"
		);

		assert_eq!(
			parse_finite_f64("0.00000000000000001e-2147483647"),
			Some(0.0)
		);
		let iterations = take_iterations();
		assert!(
			iterations <= MAX_BOUND_ITERATIONS,
			"saturated negative exponent took {iterations} iterations"
		);
	}

	/// Fixtures captured from the pre-fix parser: skipping chunks once the
	/// result is known must not change any parsed bit, including the sign of
	/// a zero and the `None`s for values outside the finite range.
	#[test]
	fn parsed_values_match_pre_fix_fixtures() {
		const FIXTURES: &[(&str, Option<u64>)] = &[
			// Ordinary numbers.
			("16", Some(4_625_196_817_309_499_392)),
			("3.14", Some(4_614_253_070_214_989_087)),
			("-2.75", Some(13_836_746_905_142_427_648)),
			("0.1", Some(4_591_870_180_066_957_722)),
			("123456789.123456789", Some(4_728_057_454_355_442_549)),
			(".5", Some(4_602_678_819_172_646_912)),
			("5.", Some(4_617_315_517_961_601_024)),
			("+1.5e2", Some(4_639_481_672_377_565_184)),
			// Limits of the double range in both directions.
			("1.7976931348623157e308", Some(9_218_868_437_227_405_308)),
			("1.7976931348623158e308", None),
			("1e309", None),
			("-1e309", None),
			("1.8e308", None),
			("9.9e307", Some(9_214_821_554_663_686_527)),
			("1e308", Some(9_214_871_658_872_686_753)),
			("1.5e308", Some(9_217_376_869_322_697_968)),
			("2.2250738585072014e-308", Some(4_503_599_627_370_496)),
			("2.2250738585072011e-308", Some(4_503_599_627_370_495)),
			("2.3e-308", Some(4_655_251_826_068_145)),
			("5e-324", Some(1)),
			("-5e-324", Some(9_223_372_036_854_775_809)),
			("4.9e-324", Some(1)),
			("1e-322", Some(20)),
			("1e-323", Some(2)),
			("3e-324", Some(1)),
			("1e-325", Some(0)),
			("1e-400", Some(0)),
			("-1e-400", Some(9_223_372_036_854_775_808)),
			// Largest and smallest exponents the parser accepts.
			("1e2147483647", None),
			("-1e2147483647", None),
			("1e-2147483647", Some(0)),
			("-1e-2147483647", Some(9_223_372_036_854_775_808)),
			("0.00000000000000001e-2147483647", Some(0)),
			// Signed zeros.
			("0", Some(0)),
			("-0", Some(9_223_372_036_854_775_808)),
			("0.0", Some(0)),
			("-0.0", Some(9_223_372_036_854_775_808)),
			("0e10", Some(0)),
			("-0e2147483647", Some(9_223_372_036_854_775_808)),
			("0e-2147483647", Some(0)),
			("0.00000", Some(0)),
			// Exponents just either side of a 22-digit chunk boundary.
			("1e21", Some(4_921_056_587_992_461_136)),
			("1e22", Some(4_936_209_963_552_724_370)),
			("1e23", Some(4_950_912_855_330_343_670)),
			("9e21", Some(4_935_521_061_190_978_874)),
			("9e22", Some(4_950_316_808_882_589_764)),
			("9e23", Some(4_965_168_712_272_147_541)),
			("1e43", Some(5_250_267_901_928_720_505)),
			("1e44", Some(5_265_253_074_562_153_804)),
			("1e45", Some(5_280_026_050_892_618_911)),
			("1e-21", Some(4_292_743_757_239_851_855)),
			("1e-22", Some(4_277_919_505_920_253_670)),
			("1e-23", Some(4_262_707_295_203_537_490)),
			("1e-43", Some(3_963_685_753_846_975_329)),
			("1e-44", Some(3_948_684_364_170_478_952)),
			("1e-45", Some(3_933_566_627_244_108_474)),
			("123456789e22", Some(5_057_307_314_742_747_760)),
			("123456789e44", Some(5_386_445_482_965_027_812)),
			("123456789e-22", Some(4_398_834_640_320_138_593)),
			("123456789e-44", Some(4_069_637_370_866_004_615)),
		];

		for (input, expected) in FIXTURES {
			assert_eq!(
				parse_finite_f64(input).map(f64::to_bits),
				*expected,
				"parsing `{input}` changed value"
			);
		}
	}
}
