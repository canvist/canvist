//! Compact, linear-time `PikeVM` regular expression engine for input and paste
//! rules.
//!
//! Supports the full syntax extensions use (anchors `^`/`$`, `.`, literals,
//! escapes `\s`/`\S`/`\d`/`\D`/`\w`/`\W`/`\n`/`\t`/`\r`, character classes
//! `[...]`/`[^...]` with ranges, capturing `(...)` and non-capturing `(?:...)`
//! groups, alternation `|`, and greedy/lazy quantifiers `*`, `+`, `?`,
//! `{n}`, `{n,m}`, `{n,}`) with guaranteed O(N * M) worst-case runtime and a
//! fraction of the WebAssembly footprint of a general regex crate.

use std::ops::Range;

/// Maximum repetition count allowed in `{n,m}` quantifiers.
const MAX_REPEAT: usize = 64;

/// Upper exclusive bound of ASCII bytes tracked in `StartSet`'s bitmask.
const ASCII_LIMIT: u8 = 128;

/// Compact set of characters that can begin a match of an anchored pattern.
#[derive(Clone, Copy, Debug)]
struct StartSet {
	ascii: u128,
	non_ascii: bool,
	nullable: bool,
}

impl StartSet {
	const EMPTY: Self = Self {
		ascii: 0,
		non_ascii: false,
		nullable: true,
	};

	fn allows_start(self, text: &str) -> bool {
		if self.nullable {
			return true;
		}

		match text.as_bytes().first() {
			None => false,
			Some(&byte) if byte < ASCII_LIMIT => (self.ascii & (1u128 << byte)) != 0,
			Some(_) => self.non_ascii,
		}
	}
}

/// Required ASCII literal bytes that must appear in any match of a pattern.
#[derive(Clone, Copy, Debug, Default)]
struct RequiredBytes {
	/// Rarest required byte and the minimum number of times it must occur.
	primary: Option<(u8, u8)>,
	/// Optional second distinct required byte (breaks ties against trailing
	/// trigger characters such as `>` in `->` or `)` in `(c)`).
	secondary: Option<u8>,
}

/// A compiled regular expression.
#[derive(Clone, Debug)]
pub(crate) struct Regex {
	source: String,
	program: Vec<Inst>,
	classes: Vec<CharClass>,
	slots: usize,
	anchored_start: bool,
	start_set: StartSet,
	required: RequiredBytes,
}

/// Number of capture slot endpoints kept inline on the stack (8 capture groups
/// including group 0), eliminating heap allocations during `PikeVM` execution.
const INLINE_SLOTS: usize = 16;

/// Sentinel value representing an unset capture slot in inline `[u32; 16]` buffers.
const EMPTY_SLOT: u32 = u32::MAX;

/// Capture slot storage: inline stack buffer for normal patterns, heap fallback
/// for patterns with more than 8 capture groups or offsets `>= u32::MAX`.
#[allow(
	variant_size_differences,
	reason = "inline stack capture buffer is the common case on all targets including 32-bit \
	          wasm32"
)]
#[derive(Clone, Debug)]
enum CaptureSlots {
	Inline { data: [u32; INLINE_SLOTS], len: u8 },
	Heap(Vec<Option<usize>>),
}

/// Capture ranges from one match, indexed by capture group (0 = whole match).
#[derive(Clone, Debug)]
pub(crate) struct Captures {
	slots: CaptureSlots,
}

impl Captures {
	pub(crate) fn len(&self) -> usize {
		match &self.slots {
			CaptureSlots::Inline { len, .. } => (*len as usize) / 2,
			CaptureSlots::Heap(slots) => slots.len() / 2,
		}
	}

	pub(crate) fn get(&self, index: usize) -> Option<Range<usize>> {
		match &self.slots {
			CaptureSlots::Inline { data, len } => {
				let start_idx = index * 2;
				let end_idx = start_idx + 1;

				if end_idx >= *len as usize {
					return None;
				}

				let start = data[start_idx];
				let end = data[end_idx];

				if start == EMPTY_SLOT || end == EMPTY_SLOT {
					return None;
				}

				Some(start as usize..end as usize)
			}
			CaptureSlots::Heap(slots) => {
				let start = *slots.get(index * 2)?;
				let end = *slots.get(index * 2 + 1)?;
				Some(start?..end?)
			}
		}
	}
}

#[derive(Clone, Debug)]
enum Inst {
	Char(char),
	Any,
	Class(usize),
	AnchorStart,
	AnchorEnd,
	Jmp(usize),
	/// Prefer first branch over second (leftmost-first).
	Split(usize, usize),
	Save(usize),
	Match,
}

#[derive(Clone, Debug)]
struct CharClass {
	negated: bool,
	items: Vec<ClassItem>,
}

#[derive(Clone, Copy, Debug)]
enum ClassItem {
	Single(char),
	Range(char, char),
	Space,
	NotSpace,
	Digit,
	NotDigit,
	Word,
	NotWord,
}

impl CharClass {
	fn matches(&self, ch: char) -> bool {
		let matched = self.items.iter().any(|item| {
			match *item {
				ClassItem::Single(c) => ch == c,
				ClassItem::Range(a, b) => ch >= a && ch <= b,
				ClassItem::Space => is_space(ch),
				ClassItem::NotSpace => !is_space(ch),
				ClassItem::Digit => ch.is_ascii_digit(),
				ClassItem::NotDigit => !ch.is_ascii_digit(),
				ClassItem::Word => is_word(ch),
				ClassItem::NotWord => !is_word(ch),
			}
		});
		if self.negated { !matched } else { matched }
	}
}

fn is_space(ch: char) -> bool {
	matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C')
}

fn is_word(ch: char) -> bool {
	ch.is_ascii_alphanumeric() || ch == '_'
}

/// AST node produced by the parser before bytecode emission.
#[derive(Clone, Debug)]
enum Expr {
	Empty,
	Char(char),
	Any,
	Class(usize),
	AnchorStart,
	AnchorEnd,
	Concat(Vec<Expr>),
	Alt(Vec<Expr>),
	Group {
		capture: Option<usize>,
		body: Box<Expr>,
	},
	Repeat {
		body: Box<Expr>,
		min: usize,
		max: Option<usize>,
		greedy: bool,
	},
}

struct Parser<'a> {
	chars: Vec<char>,
	pos: usize,
	classes: Vec<CharClass>,
	captures: usize,
	_source: &'a str,
}

impl<'a> Parser<'a> {
	fn new(source: &'a str) -> Self {
		Self {
			chars: source.chars().collect(),
			pos: 0,
			classes: Vec::new(),
			captures: 1,
			_source: source,
		}
	}

	fn peek(&self) -> Option<char> {
		self.chars.get(self.pos).copied()
	}

	fn next(&mut self) -> Option<char> {
		let ch = self.peek()?;
		self.pos += 1;
		Some(ch)
	}

	fn parse(mut self) -> Result<(Expr, Vec<CharClass>, usize), String> {
		let expr = self.parse_alt()?;
		if self.peek().is_some() {
			return Err("unexpected closing parenthesis".to_owned());
		}
		Ok((expr, self.classes, self.captures))
	}

	fn parse_alt(&mut self) -> Result<Expr, String> {
		let mut branches = vec![self.parse_concat()?];
		while self.peek() == Some('|') {
			self.next();
			branches.push(self.parse_concat()?);
		}
		if branches.len() == 1 {
			Ok(branches.pop().unwrap_or(Expr::Empty))
		} else {
			Ok(Expr::Alt(branches))
		}
	}

	fn parse_concat(&mut self) -> Result<Expr, String> {
		let mut items = Vec::new();
		while let Some(ch) = self.peek() {
			if ch == '|' || ch == ')' {
				break;
			}
			items.push(self.parse_quantified()?);
		}
		match items.len() {
			0 => Ok(Expr::Empty),
			1 => Ok(items.pop().unwrap_or(Expr::Empty)),
			_ => Ok(Expr::Concat(items)),
		}
	}

	fn parse_quantified(&mut self) -> Result<Expr, String> {
		let mut atom = self.parse_atom()?;
		loop {
			let (min, max) = match self.peek() {
				Some('*') => {
					self.next();
					(0, None)
				}
				Some('+') => {
					self.next();
					(1, None)
				}
				Some('?') => {
					self.next();
					(0, Some(1))
				}
				Some('{') => self.parse_braces()?,
				_ => break,
			};

			if matches!(atom, Expr::Empty | Expr::AnchorStart | Expr::AnchorEnd) {
				return Err("quantifier requires a repeatable atom".to_owned());
			}

			let greedy = !self.consume_if('?');

			atom = Expr::Repeat {
				body: Box::new(atom),
				min,
				max,
				greedy,
			};
		}

		Ok(atom)
	}

	fn consume_if(&mut self, expected: char) -> bool {
		if self.peek() == Some(expected) {
			self.next();

			return true;
		}

		false
	}

	fn parse_braces(&mut self) -> Result<(usize, Option<usize>), String> {
		self.next(); // consume '{'
		let min = self.parse_uint()?;
		let max = match self.peek() {
			Some('}') => {
				self.next();
				Some(min)
			}
			Some(',') => {
				self.next();
				self.parse_brace_upper(min)?
			}
			_ => return Err("invalid repetition quantifier".to_owned()),
		};

		if min > MAX_REPEAT || max.is_some_and(|m| m > MAX_REPEAT) {
			return Err("repetition count too large".to_owned());
		}

		Ok((min, max))
	}

	fn parse_brace_upper(&mut self, min: usize) -> Result<Option<usize>, String> {
		if self.consume_if('}') {
			return Ok(None);
		}

		let upper = self.parse_uint()?;

		if self.next() != Some('}') {
			return Err("unclosed repetition brace".to_owned());
		}

		if upper < min {
			return Err("repetition range out of order".to_owned());
		}

		Ok(Some(upper))
	}

	fn parse_uint(&mut self) -> Result<usize, String> {
		let start = self.pos;
		let mut value = 0usize;

		while let Some(digit) = self.peek().and_then(|ch| ch.to_digit(10)) {
			self.next();
			value = value
				.checked_mul(10)
				.and_then(|v| v.checked_add(digit as usize))
				.ok_or_else(|| "repetition count overflow".to_owned())?;
		}

		if self.pos == start {
			return Err("expected number in repetition".to_owned());
		}

		Ok(value)
	}

	fn parse_atom(&mut self) -> Result<Expr, String> {
		let Some(ch) = self.next() else {
			return Err("unexpected end of pattern".to_owned());
		};

		match ch {
			'^' => Ok(Expr::AnchorStart),
			'$' => Ok(Expr::AnchorEnd),
			'.' => Ok(Expr::Any),
			'(' => self.parse_group(),
			'[' => self.parse_class(),
			'\\' => self.parse_escape(),
			'*' | '+' | '?' | '{' | ')' | '|' => Err(format!("unexpected '{ch}' in pattern")),
			lit => Ok(Expr::Char(lit)),
		}
	}

	fn parse_group(&mut self) -> Result<Expr, String> {
		let capture = if self.peek() == Some('?') {
			self.next();
			if self.next() != Some(':') {
				return Err("unsupported group syntax".to_owned());
			}
			None
		} else {
			let index = self.captures;
			self.captures += 1;
			Some(index)
		};

		let body = self.parse_alt()?;
		if self.next() != Some(')') {
			return Err("unclosed group".to_owned());
		}

		Ok(Expr::Group {
			capture,
			body: Box::new(body),
		})
	}

	fn parse_escape(&mut self) -> Result<Expr, String> {
		let Some(ch) = self.next() else {
			return Err("trailing backslash".to_owned());
		};

		let item = match ch {
			's' => Some(ClassItem::Space),
			'S' => Some(ClassItem::NotSpace),
			'd' => Some(ClassItem::Digit),
			'D' => Some(ClassItem::NotDigit),
			'w' => Some(ClassItem::Word),
			'W' => Some(ClassItem::NotWord),
			'n' => return Ok(Expr::Char('\n')),
			't' => return Ok(Expr::Char('\t')),
			'r' => return Ok(Expr::Char('\r')),
			other => return Ok(Expr::Char(other)),
		};

		let idx = self.classes.len();
		self.classes.push(CharClass {
			negated: false,
			items: vec![item.expect("checked")],
		});
		Ok(Expr::Class(idx))
	}

	fn parse_class(&mut self) -> Result<Expr, String> {
		let negated = if self.peek() == Some('^') {
			self.next();
			true
		} else {
			false
		};

		let mut items = Vec::new();
		let mut first = true;

		while let Some(ch) = self.peek() {
			if ch == ']' && !first {
				self.next();
				let idx = self.classes.len();
				self.classes.push(CharClass { negated, items });
				return Ok(Expr::Class(idx));
			}
			first = false;

			let item = self.parse_class_entry()?;
			items.push(item);
		}

		Err("unclosed character class".to_owned())
	}

	fn parse_class_entry(&mut self) -> Result<ClassItem, String> {
		let item = self.parse_class_item()?;
		let ClassItem::Single(start) = item else {
			return Ok(item);
		};

		let is_range = self.peek() == Some('-')
			&& self
				.chars
				.get(self.pos + 1)
				.is_some_and(|&next| next != ']');

		if !is_range {
			return Ok(item);
		}

		self.next(); // consume '-'
		let ClassItem::Single(end) = self.parse_class_item()? else {
			return Err("invalid character class range".to_owned());
		};

		if end < start {
			return Err("character class range out of order".to_owned());
		}

		Ok(ClassItem::Range(start, end))
	}

	fn parse_class_item(&mut self) -> Result<ClassItem, String> {
		let Some(ch) = self.next() else {
			return Err("unclosed character class".to_owned());
		};

		if ch != '\\' {
			return Ok(ClassItem::Single(ch));
		}

		let Some(esc) = self.next() else {
			return Err("trailing backslash in class".to_owned());
		};

		Ok(match esc {
			's' => ClassItem::Space,
			'S' => ClassItem::NotSpace,
			'd' => ClassItem::Digit,
			'D' => ClassItem::NotDigit,
			'w' => ClassItem::Word,
			'W' => ClassItem::NotWord,
			'n' => ClassItem::Single('\n'),
			't' => ClassItem::Single('\t'),
			'r' => ClassItem::Single('\r'),
			other => ClassItem::Single(other),
		})
	}
}

fn compile_expr(expr: &Expr, out: &mut Vec<Inst>) {
	match expr {
		Expr::Empty => {}
		Expr::Char(c) => out.push(Inst::Char(*c)),
		Expr::Any => out.push(Inst::Any),
		Expr::Class(idx) => out.push(Inst::Class(*idx)),
		Expr::AnchorStart => out.push(Inst::AnchorStart),
		Expr::AnchorEnd => out.push(Inst::AnchorEnd),
		Expr::Concat(items) => {
			for item in items {
				compile_expr(item, out);
			}
		}
		Expr::Alt(branches) => compile_alt(branches, out),
		Expr::Group { capture, body } => compile_group(*capture, body, out),
		Expr::Repeat {
			body,
			min,
			max,
			greedy,
		} => compile_repeat(body, *min, *max, *greedy, out),
	}
}

fn compile_group(capture: Option<usize>, body: &Expr, out: &mut Vec<Inst>) {
	let Some(index) = capture else {
		compile_expr(body, out);

		return;
	};

	out.push(Inst::Save(index * 2));
	compile_expr(body, out);
	out.push(Inst::Save(index * 2 + 1));
}

fn compile_alt(branches: &[Expr], out: &mut Vec<Inst>) {
	if branches.is_empty() {
		return;
	}

	let mut jumps = Vec::with_capacity(branches.len().saturating_sub(1));

	for (i, branch) in branches.iter().enumerate() {
		if i + 1 == branches.len() {
			compile_expr(branch, out);
			continue;
		}

		let split_pc = out.len();
		out.push(Inst::Split(0, 0));
		let left_start = out.len();
		compile_expr(branch, out);
		let jmp_pc = out.len();
		out.push(Inst::Jmp(0));
		jumps.push(jmp_pc);
		out[split_pc] = Inst::Split(left_start, out.len());
	}

	let end = out.len();

	for jmp_pc in jumps {
		out[jmp_pc] = Inst::Jmp(end);
	}
}

fn split_inst(greedy: bool, body_start: usize, after: usize) -> Inst {
	if greedy {
		Inst::Split(body_start, after)
	} else {
		Inst::Split(after, body_start)
	}
}

fn compile_repeat(body: &Expr, min: usize, max: Option<usize>, greedy: bool, out: &mut Vec<Inst>) {
	for _ in 0..min {
		compile_expr(body, out);
	}

	if let Some(upper) = max {
		for _ in min..upper {
			let split_pc = out.len();
			out.push(Inst::Split(0, 0));
			let body_start = out.len();
			compile_expr(body, out);
			out[split_pc] = split_inst(greedy, body_start, out.len());
		}

		return;
	}

	let split_pc = out.len();
	out.push(Inst::Split(0, 0));
	let body_start = out.len();
	compile_expr(body, out);
	out.push(Inst::Jmp(split_pc));
	out[split_pc] = split_inst(greedy, body_start, out.len());
}

fn start_set_for_class(class: &CharClass) -> StartSet {
	let mut ascii = 0u128;

	for byte in 0..ASCII_LIMIT {
		if class.matches(char::from(byte)) {
			ascii |= 1u128 << byte;
		}
	}

	let non_ascii = class.negated
		|| class.items.iter().any(|item| {
			matches!(
				*item,
				ClassItem::NotSpace | ClassItem::NotDigit | ClassItem::NotWord
			) || matches!(*item, ClassItem::Single(ch) if !ch.is_ascii())
				|| matches!(*item, ClassItem::Range(_, end) if !end.is_ascii())
		});

	StartSet {
		ascii,
		non_ascii,
		nullable: false,
	}
}

fn merge_start_sets(first: StartSet, second: StartSet) -> StartSet {
	StartSet {
		ascii: first.ascii | second.ascii,
		non_ascii: first.non_ascii || second.non_ascii,
		nullable: first.nullable || second.nullable,
	}
}

fn compute_start_set(expr: &Expr, classes: &[CharClass]) -> StartSet {
	match expr {
		Expr::Empty | Expr::AnchorStart | Expr::AnchorEnd => StartSet::EMPTY,
		Expr::Char(ch) if ch.is_ascii() => {
			StartSet {
				ascii: 1u128 << (*ch as u32),
				non_ascii: false,
				nullable: false,
			}
		}
		Expr::Char(_) => {
			StartSet {
				ascii: 0,
				non_ascii: true,
				nullable: false,
			}
		}
		Expr::Any => {
			StartSet {
				ascii: !0u128 ^ (1u128 << u32::from(b'\n')),
				non_ascii: true,
				nullable: false,
			}
		}
		Expr::Class(idx) => start_set_for_class(&classes[*idx]),
		Expr::Group { body, .. } => compute_start_set(body, classes),
		Expr::Concat(items) => compute_concat_start_set(items, classes),
		Expr::Alt(branches) => {
			branches.iter().fold(
				StartSet {
					ascii: 0,
					non_ascii: false,
					nullable: false,
				},
				|acc, branch| merge_start_sets(acc, compute_start_set(branch, classes)),
			)
		}
		Expr::Repeat { body, min, .. } => {
			let mut set = compute_start_set(body, classes);

			if *min == 0 {
				set.nullable = true;
			}

			set
		}
	}
}

fn compute_concat_start_set(items: &[Expr], classes: &[CharClass]) -> StartSet {
	let mut acc = StartSet::EMPTY;

	for item in items {
		let next = compute_start_set(item, classes);
		acc.ascii |= next.ascii;
		acc.non_ascii |= next.non_ascii;

		if !next.nullable {
			acc.nullable = false;

			return acc;
		}
	}

	acc
}

const RARITY_PUNCTUATION: u8 = 3;
const RARITY_ALNUM: u8 = 2;
const RARITY_OTHER: u8 = 1;

/// Rank candidate required literal bytes so rare markdown punctuation beats
/// common spaces or letters.
fn byte_rarity(byte: u8) -> u8 {
	if byte.is_ascii_punctuation() {
		RARITY_PUNCTUATION
	} else if byte.is_ascii_alphanumeric() {
		RARITY_ALNUM
	} else {
		RARITY_OTHER
	}
}

/// Count the minimum number of times each ASCII byte must appear in any match
/// of `expr`, recording the left-to-right first-seen position in `order`.
fn collect_required_counts(
	expr: &Expr,
	order: &mut [u16; ASCII_LIMIT as usize],
	cursor: &mut u16,
) -> [u8; ASCII_LIMIT as usize] {
	match expr {
		Expr::Char(ch) if ch.is_ascii() => record_single_char(*ch as usize, order, cursor),
		Expr::Group { body, .. } => collect_required_counts(body, order, cursor),
		Expr::Repeat { body, min, .. } if *min > 0 => {
			collect_repeat_counts(body, *min, order, cursor)
		}
		Expr::Concat(items) => collect_concat_counts(items, order, cursor),
		Expr::Alt(branches) => collect_alt_counts(branches, order, cursor),
		_ => [0u8; ASCII_LIMIT as usize],
	}
}

fn record_single_char(
	idx: usize,
	order: &mut [u16; ASCII_LIMIT as usize],
	cursor: &mut u16,
) -> [u8; ASCII_LIMIT as usize] {
	let mut counts = [0u8; ASCII_LIMIT as usize];
	counts[idx] = 1;

	if order[idx] == u16::MAX {
		order[idx] = *cursor;
		*cursor = cursor.saturating_add(1);
	}

	counts
}

fn collect_repeat_counts(
	body: &Expr,
	min: usize,
	order: &mut [u16; ASCII_LIMIT as usize],
	cursor: &mut u16,
) -> [u8; ASCII_LIMIT as usize] {
	let mut counts = collect_required_counts(body, order, cursor);
	let factor = u8::try_from(min).unwrap_or(u8::MAX);

	for slot in &mut counts {
		*slot = slot.saturating_mul(factor);
	}

	counts
}

fn collect_concat_counts(
	items: &[Expr],
	order: &mut [u16; ASCII_LIMIT as usize],
	cursor: &mut u16,
) -> [u8; ASCII_LIMIT as usize] {
	let mut counts = [0u8; ASCII_LIMIT as usize];

	for item in items {
		let part = collect_required_counts(item, order, cursor);

		for (slot, &count) in counts.iter_mut().zip(&part) {
			*slot = slot.saturating_add(count);
		}
	}

	counts
}

fn collect_alt_counts(
	branches: &[Expr],
	order: &mut [u16; ASCII_LIMIT as usize],
	cursor: &mut u16,
) -> [u8; ASCII_LIMIT as usize] {
	let Some((first, rest)) = branches.split_first() else {
		return [0u8; ASCII_LIMIT as usize];
	};
	let mut counts = collect_required_counts(first, order, cursor);

	for branch in rest {
		let other = collect_required_counts(branch, order, cursor);

		for (slot, &count) in counts.iter_mut().zip(&other) {
			*slot = (*slot).min(count);
		}
	}

	counts
}

fn compute_required_bytes(expr: &Expr) -> RequiredBytes {
	let mut order = [u16::MAX; ASCII_LIMIT as usize];
	let mut cursor = 0u16;
	let counts = collect_required_counts(expr, &mut order, &mut cursor);

	let mut best: Option<(u8, u8, u16)> = None;
	let mut second: Option<(u8, u8, u16)> = None;
	let rank = |byte: u8, count: u8, pos: u16| (byte_rarity(byte), count, std::cmp::Reverse(pos));

	for byte in 0..ASCII_LIMIT {
		let count = counts[byte as usize];

		if count == 0 {
			continue;
		}

		let candidate = (byte, count, order[byte as usize]);
		let cand_rank = rank(candidate.0, candidate.1, candidate.2);

		if best.is_none_or(|b| cand_rank > rank(b.0, b.1, b.2)) {
			second = best;
			best = Some(candidate);
		} else if second.is_none_or(|s| cand_rank > rank(s.0, s.1, s.2)) {
			second = Some(candidate);
		}
	}

	RequiredBytes {
		primary: best.map(|(byte, count, _)| (byte, count)),
		secondary: second.map(|(byte, ..)| byte),
	}
}

fn is_anchored_start(expr: &Expr) -> bool {
	match expr {
		Expr::AnchorStart => true,
		Expr::Concat(items) => items.first().is_some_and(is_anchored_start),
		Expr::Group { body, .. } => is_anchored_start(body),
		Expr::Alt(branches) => !branches.is_empty() && branches.iter().all(is_anchored_start),
		_ => false,
	}
}

fn haystack_has_bytes(haystack: &[u8], byte: u8, min_count: u8) -> bool {
	if min_count == 1 {
		return haystack.contains(&byte);
	}

	let mut seen = 0u8;

	for &candidate in haystack {
		if candidate != byte {
			continue;
		}

		seen += 1;

		if seen >= min_count {
			return true;
		}
	}

	false
}

impl Regex {
	pub(crate) fn new(pattern: &str) -> Result<Self, String> {
		let (expr, classes, captures) = Parser::new(pattern).parse()?;
		let anchored_start = is_anchored_start(&expr);
		let start_set = if anchored_start {
			compute_start_set(&expr, &classes)
		} else {
			StartSet::EMPTY
		};

		let required = compute_required_bytes(&expr);
		let mut program = Vec::new();
		program.push(Inst::Save(0));
		compile_expr(&expr, &mut program);
		program.push(Inst::Save(1));
		program.push(Inst::Match);

		Ok(Self {
			source: pattern.to_owned(),
			program,
			classes,
			slots: captures * 2,
			anchored_start,
			start_set,
			required,
		})
	}

	pub(crate) fn as_str(&self) -> &str {
		&self.source
	}

	pub(crate) fn is_match(&self, text: &str) -> bool {
		!self.prefilter_rejects(text, 0) && self.run_match_only(text, 0)
	}

	pub(crate) fn captures(&self, text: &str) -> Option<Captures> {
		self.run_captures(text, 0)
	}

	pub(crate) fn captures_iter<'a>(&'a self, text: &'a str) -> CapturesIter<'a> {
		CapturesIter {
			regex: self,
			text,
			pos: 0,
			done: false,
		}
	}

	fn inst_matches_char(&self, inst: &Inst, ch: char) -> bool {
		match *inst {
			Inst::Char(expected) => ch == expected,
			Inst::Any => ch != '\n',
			Inst::Class(idx) => self.classes[idx].matches(ch),
			_ => false,
		}
	}

	/// Fast zero-allocation rejection using the compiled start-byte mask and
	/// required literal bytes before spawning `PikeVM` state.
	fn prefilter_rejects(&self, text: &str, start_from: usize) -> bool {
		if self.anchored_start && start_from == 0 && !self.start_set.allows_start(text) {
			return true;
		}

		let haystack = &text.as_bytes()[start_from..];

		if let Some((byte, min_count)) = self.required.primary
			&& !haystack_has_bytes(haystack, byte, min_count)
		{
			return true;
		}

		self.required
			.secondary
			.is_some_and(|byte| !haystack.contains(&byte))
	}

	/// Execute the `PikeVM` starting at byte offset `start_from` in `text`,
	/// returning leftmost-first captures.
	fn run_captures(&self, text: &str, start_from: usize) -> Option<Captures> {
		if self.prefilter_rejects(text, start_from) {
			return None;
		}

		let use_inline = self.slots <= INLINE_SLOTS && text.len() < EMPTY_SLOT as usize;
		let mut current: Vec<(usize, CaptureSlots)> = Vec::new();
		let mut next: Vec<(usize, CaptureSlots)> = Vec::new();
		let mut stack: Vec<(usize, CaptureSlots)> = Vec::new();
		let mut visited_inline = [0u32; 64];
		let mut visited_heap = Vec::new();

		let visited: &mut [u32] = if self.program.len() <= visited_inline.len() {
			&mut visited_inline[..self.program.len()]
		} else {
			visited_heap.resize(self.program.len(), 0);
			&mut visited_heap
		};

		let mut epoch: u32 = 1;
		let mut best: Option<CaptureSlots> = None;
		let mut iter = text[start_from..].char_indices();
		let mut pos = start_from;

		loop {
			let next_char = iter.next().map(|(_, ch)| ch);
			let next_pos = next_char.map_or(pos, |ch| pos + ch.len_utf8());

			if best.is_none() && (pos == start_from || !self.anchored_start) {
				let init_slots = if use_inline {
					CaptureSlots::Inline {
						data: [EMPTY_SLOT; INLINE_SLOTS],
						len: self.slots as u8,
					}
				} else {
					CaptureSlots::Heap(vec![None; self.slots])
				};
				self.add_thread_captures(
					&mut current,
					&mut stack,
					0,
					pos,
					text.len(),
					init_slots,
					visited,
					epoch,
				);
			}

			if current.is_empty() && best.is_some() {
				break;
			}

			epoch = advance_epoch(epoch, visited);
			next.clear();

			if let Some(matched) = self.step_captures(
				&mut current,
				&mut next,
				&mut stack,
				next_char,
				next_pos,
				text.len(),
				visited,
				epoch,
			) {
				best = Some(matched);
			}

			std::mem::swap(&mut current, &mut next);

			if next_char.is_none() {
				break;
			}

			pos = next_pos;
		}

		best.map(|slots| Captures { slots })
	}

	/// Fast `is_match` path: tracks only instruction indices (`usize`), never
	/// allocating or copying capture slot arrays.
	fn run_match_only(&self, text: &str, start_from: usize) -> bool {
		let mut current: Vec<usize> = Vec::new();
		let mut next: Vec<usize> = Vec::new();
		let mut stack: Vec<usize> = Vec::new();
		let mut visited_inline = [0u32; 64];
		let mut visited_heap = Vec::new();

		let visited: &mut [u32] = if self.program.len() <= visited_inline.len() {
			&mut visited_inline[..self.program.len()]
		} else {
			visited_heap.resize(self.program.len(), 0);
			&mut visited_heap
		};

		let mut epoch: u32 = 1;
		let mut iter = text[start_from..].char_indices();
		let mut pos = start_from;

		loop {
			let next_char = iter.next().map(|(_, ch)| ch);
			let next_pos = next_char.map_or(pos, |ch| pos + ch.len_utf8());

			if pos == start_from || !self.anchored_start {
				self.add_thread_no_caps(
					&mut current,
					&mut stack,
					0,
					pos,
					text.len(),
					visited,
					epoch,
				);
			}

			epoch = advance_epoch(epoch, visited);
			next.clear();

			if self.step_match_only(
				&mut current,
				&mut next,
				&mut stack,
				next_char,
				next_pos,
				text.len(),
				visited,
				epoch,
			) {
				return true;
			}

			std::mem::swap(&mut current, &mut next);

			if next_char.is_none() {
				break;
			}

			pos = next_pos;
		}

		false
	}

	#[allow(clippy::too_many_arguments)]
	fn step_match_only(
		&self,
		current: &mut Vec<usize>,
		next: &mut Vec<usize>,
		stack: &mut Vec<usize>,
		next_char: Option<char>,
		next_pos: usize,
		text_len: usize,
		visited: &mut [u32],
		epoch: u32,
	) -> bool {
		for inst_idx in current.drain(..) {
			let inst = &self.program[inst_idx];

			if matches!(inst, Inst::Match) {
				return true;
			}

			if let Some(ch) = next_char
				&& self.inst_matches_char(inst, ch)
			{
				self.add_thread_no_caps(
					next,
					stack,
					inst_idx + 1,
					next_pos,
					text_len,
					visited,
					epoch,
				);
			}
		}

		false
	}

	/// Expand epsilon transitions from `pc` without tracking capture slots,
	/// deduplicating states per step via `visited`/`epoch`.
	#[allow(clippy::too_many_arguments)]
	fn add_thread_no_caps(
		&self,
		list: &mut Vec<usize>,
		stack: &mut Vec<usize>,
		pc: usize,
		pos: usize,
		text_len: usize,
		visited: &mut [u32],
		epoch: u32,
	) {
		stack.clear();
		stack.push(pc);

		while let Some(pc) = stack.pop() {
			if visited[pc] == epoch {
				continue;
			}

			visited[pc] = epoch;

			match self.program[pc] {
				Inst::Jmp(target) => stack.push(target),
				Inst::Save(_) => stack.push(pc + 1),
				Inst::Split(a, b) => {
					stack.push(b);
					stack.push(a);
				}
				Inst::AnchorStart if pos == 0 => stack.push(pc + 1),
				Inst::AnchorEnd if pos == text_len => stack.push(pc + 1),
				Inst::AnchorStart | Inst::AnchorEnd => {}
				_ => list.push(pc),
			}
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn step_captures(
		&self,
		current: &mut Vec<(usize, CaptureSlots)>,
		next: &mut Vec<(usize, CaptureSlots)>,
		stack: &mut Vec<(usize, CaptureSlots)>,
		next_char: Option<char>,
		next_pos: usize,
		text_len: usize,
		visited: &mut [u32],
		epoch: u32,
	) -> Option<CaptureSlots> {
		for (inst_idx, slots) in current.drain(..) {
			let inst = &self.program[inst_idx];

			if matches!(inst, Inst::Match) {
				return Some(slots);
			}

			if let Some(ch) = next_char
				&& self.inst_matches_char(inst, ch)
			{
				self.add_thread_captures(
					next,
					stack,
					inst_idx + 1,
					next_pos,
					text_len,
					slots,
					visited,
					epoch,
				);
			}
		}

		None
	}

	#[allow(clippy::too_many_arguments)]
	fn add_thread_captures(
		&self,
		list: &mut Vec<(usize, CaptureSlots)>,
		stack: &mut Vec<(usize, CaptureSlots)>,
		pc: usize,
		pos: usize,
		text_len: usize,
		slots: CaptureSlots,
		visited: &mut [u32],
		epoch: u32,
	) {
		stack.clear();
		stack.push((pc, slots));

		while let Some((pc, mut slots)) = stack.pop() {
			if visited[pc] == epoch {
				continue;
			}

			visited[pc] = epoch;

			match self.program[pc] {
				Inst::Jmp(target) => stack.push((target, slots)),
				Inst::Split(a, b) => {
					// Push b first so a is popped and explored first (leftmost-first).
					let cloned = slots.clone();
					stack.push((b, cloned));
					stack.push((a, slots));
				}
				Inst::Save(slot) if slot < self.slots => {
					match &mut slots {
						CaptureSlots::Inline { data, .. } => {
							data[slot] = pos as u32;
						}
						CaptureSlots::Heap(vec) => {
							if let Some(entry) = vec.get_mut(slot) {
								*entry = Some(pos);
							}
						}
					}
					stack.push((pc + 1, slots));
				}
				Inst::Save(_) => stack.push((pc + 1, slots)),
				Inst::AnchorStart if pos == 0 => stack.push((pc + 1, slots)),
				Inst::AnchorEnd if pos == text_len => stack.push((pc + 1, slots)),
				Inst::AnchorStart | Inst::AnchorEnd => {}
				_ => list.push((pc, slots)),
			}
		}
	}
}

pub(crate) struct CapturesIter<'a> {
	regex: &'a Regex,
	text: &'a str,
	pos: usize,
	done: bool,
}

impl Iterator for CapturesIter<'_> {
	type Item = Captures;

	fn next(&mut self) -> Option<Self::Item> {
		if self.done || self.pos > self.text.len() {
			return None;
		}

		if self.regex.anchored_start && self.pos > 0 {
			self.done = true;

			return None;
		}

		let found = self.regex.run_captures(self.text, self.pos)?;
		let whole = found.get(0)?;

		if whole.end > whole.start {
			self.pos = whole.end;
		} else if let Some(ch) = self.text[whole.end..].chars().next() {
			self.pos = whole.end + ch.len_utf8();
		} else {
			self.done = true;
		}

		Some(found)
	}
}

fn advance_epoch(epoch: u32, visited: &mut [u32]) -> u32 {
	let next = epoch.wrapping_add(1);

	if next == 0 {
		visited.fill(0);

		return 1;
	}

	next
}
