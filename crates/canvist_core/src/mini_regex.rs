//! Compact, linear-time PikeVM regular expression engine for input and paste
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

/// A compiled regular expression.
#[derive(Clone, Debug)]
pub(crate) struct Regex {
	source: String,
	program: Vec<Inst>,
	classes: Vec<CharClass>,
	slots: usize,
	anchored_start: bool,
}

/// Capture ranges from one match, indexed by capture group (0 = whole match).
#[derive(Clone, Debug)]
pub(crate) struct Captures {
	slots: Vec<Option<usize>>,
}

impl Captures {
	pub(crate) fn len(&self) -> usize {
		self.slots.len() / 2
	}

	pub(crate) fn get(&self, index: usize) -> Option<Range<usize>> {
		let start = *self.slots.get(index * 2)?;
		let end = *self.slots.get(index * 2 + 1)?;
		Some(start?..end?)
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

			let greedy = if self.peek() == Some('?') {
				self.next();
				false
			} else {
				true
			};

			atom = Expr::Repeat {
				body: Box::new(atom),
				min,
				max,
				greedy,
			};
		}
		Ok(atom)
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
				if self.peek() == Some('}') {
					self.next();
					None
				} else {
					let upper = self.parse_uint()?;
					if self.next() != Some('}') {
						return Err("unclosed repetition brace".to_owned());
					}
					if upper < min {
						return Err("repetition range out of order".to_owned());
					}
					Some(upper)
				}
			}
			_ => return Err("invalid repetition quantifier".to_owned()),
		};

		if min > MAX_REPEAT || max.is_some_and(|m| m > MAX_REPEAT) {
			return Err("repetition count too large".to_owned());
		}

		Ok((min, max))
	}

	fn parse_uint(&mut self) -> Result<usize, String> {
		let start = self.pos;
		let mut value = 0usize;
		while let Some(ch) = self.peek() {
			if let Some(digit) = ch.to_digit(10) {
				self.next();
				value = value
					.checked_mul(10)
					.and_then(|v| v.checked_add(digit as usize))
					.ok_or_else(|| "repetition count overflow".to_owned())?;
			} else {
				break;
			}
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

			let item = self.parse_class_item()?;
			if let ClassItem::Single(start) = item
				&& self.peek() == Some('-')
				&& self.chars.get(self.pos + 1).is_some_and(|&next| next != ']')
			{
				self.next(); // consume '-'
				let end = match self.parse_class_item()? {
					ClassItem::Single(c) => c,
					_ => return Err("invalid character class range".to_owned()),
				};
				if end < start {
					return Err("character class range out of order".to_owned());
				}
				items.push(ClassItem::Range(start, end));
			} else {
				items.push(item);
			}
		}

		Err("unclosed character class".to_owned())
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
		Expr::Alt(branches) => {
			if branches.is_empty() {
				return;
			}
			let mut jumps = Vec::with_capacity(branches.len().saturating_sub(1));
			for (i, branch) in branches.iter().enumerate() {
				let is_last = i + 1 == branches.len();
				if is_last {
					compile_expr(branch, out);
				} else {
					let split_pc = out.len();
					out.push(Inst::Split(0, 0));
					let left_start = out.len();
					compile_expr(branch, out);
					let jmp_pc = out.len();
					out.push(Inst::Jmp(0));
					jumps.push(jmp_pc);
					let right_start = out.len();
					out[split_pc] = Inst::Split(left_start, right_start);
				}
			}
			let end = out.len();
			for jmp_pc in jumps {
				out[jmp_pc] = Inst::Jmp(end);
			}
		}
		Expr::Group { capture, body } => {
			if let Some(index) = capture {
				out.push(Inst::Save(index * 2));
				compile_expr(body, out);
				out.push(Inst::Save(index * 2 + 1));
			} else {
				compile_expr(body, out);
			}
		}
		Expr::Repeat {
			body,
			min,
			max,
			greedy,
		} => {
			for _ in 0..*min {
				compile_expr(body, out);
			}

			match max {
				Some(upper) => {
					for _ in *min..*upper {
						let split_pc = out.len();
						out.push(Inst::Split(0, 0));
						let body_start = out.len();
						compile_expr(body, out);
						let after = out.len();
						out[split_pc] = if *greedy {
							Inst::Split(body_start, after)
						} else {
							Inst::Split(after, body_start)
						};
					}
				}
				None => {
					let split_pc = out.len();
					out.push(Inst::Split(0, 0));
					let body_start = out.len();
					compile_expr(body, out);
					out.push(Inst::Jmp(split_pc));
					let after = out.len();
					out[split_pc] = if *greedy {
						Inst::Split(body_start, after)
					} else {
						Inst::Split(after, body_start)
					};
				}
			}
		}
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

impl Regex {
	pub(crate) fn new(pattern: &str) -> Result<Self, String> {
		let (expr, classes, captures) = Parser::new(pattern).parse()?;
		let anchored_start = is_anchored_start(&expr);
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
		})
	}

	pub(crate) fn as_str(&self) -> &str {
		&self.source
	}

	pub(crate) fn is_match(&self, text: &str) -> bool {
		self.run(text, 0, false).is_some()
	}

	pub(crate) fn captures(&self, text: &str) -> Option<Captures> {
		self.run(text, 0, true)
	}

	pub(crate) fn captures_iter<'a>(&'a self, text: &'a str) -> CapturesIter<'a> {
		CapturesIter {
			regex: self,
			text,
			pos: 0,
			done: false,
		}
	}

	/// Execute the PikeVM starting at byte offset `start_from` in `text`.
	/// Returns leftmost-first match with capture slots when `track_captures` is
	/// true, or an empty `Captures` on match when false.
	fn run(&self, text: &str, start_from: usize, track_captures: bool) -> Option<Captures> {
		let num_inst = self.program.len();
		let mut current: Vec<(usize, Vec<Option<usize>>)> = Vec::new();
		let mut next: Vec<(usize, Vec<Option<usize>>)> = Vec::new();
		let mut stack: Vec<(usize, Vec<Option<usize>>)> = Vec::new();
		let mut visited = vec![0u32; num_inst];
		let mut epoch: u32 = 1;
		let mut best: Option<Vec<Option<usize>>> = None;

		let slots_len = if track_captures { self.slots } else { 0 };

		// Walk char boundaries from start_from..=text.len().
		let mut iter = text[start_from..].char_indices();
		let mut pos = start_from;

		loop {
			let next_char = iter.next().map(|(_, ch)| ch);
			let next_pos = next_char.map_or(pos, |ch| pos + ch.len_utf8());

			// Start a new unanchored match thread if we haven't found a match
			// yet, and either we're at start_from or the pattern isn't start-anchored.
			if best.is_none() && (pos == start_from || !self.anchored_start) {
				let init_slots = if track_captures {
					vec![None; slots_len]
				} else {
					Vec::new()
				};
				self.add_thread(
					&mut current,
					&mut stack,
					0,
					pos,
					text.len(),
					init_slots,
					&mut visited,
					epoch,
					track_captures,
				);
			}

			if current.is_empty() && best.is_some() {
				break;
			}

			epoch = epoch.wrapping_add(1);
			if epoch == 0 {
				visited.fill(0);
				epoch = 1;
			}

			next.clear();
			for (pc, slots) in current.drain(..) {
				match self.program[pc] {
					Inst::Match => {
						if !track_captures {
							return Some(Captures { slots: Vec::new() });
						}
						best = Some(slots);
						// Leftmost-first: lower-priority threads at this or later
						// start positions cannot beat this match.
						break;
					}
					Inst::Char(expected) => {
						if next_char == Some(expected) {
							self.add_thread(
								&mut next,
								&mut stack,
								pc + 1,
								next_pos,
								text.len(),
								slots,
								&mut visited,
								epoch,
								track_captures,
							);
						}
					}
					Inst::Any => {
						if let Some(ch) = next_char
							&& ch != '\n'
						{
							self.add_thread(
								&mut next,
								&mut stack,
								pc + 1,
								next_pos,
								text.len(),
								slots,
								&mut visited,
								epoch,
								track_captures,
							);
						}
					}
					Inst::Class(idx) => {
						if let Some(ch) = next_char
							&& self.classes[idx].matches(ch)
						{
							self.add_thread(
								&mut next,
								&mut stack,
								pc + 1,
								next_pos,
								text.len(),
								slots,
								&mut visited,
								epoch,
								track_captures,
							);
						}
					}
					_ => {}
				}
			}

			std::mem::swap(&mut current, &mut next);

			if next_char.is_none() {
				break;
			}
			pos = next_pos;
		}

		best.map(|slots| Captures { slots })
	}

	#[allow(clippy::too_many_arguments)]
	fn add_thread(
		&self,
		list: &mut Vec<(usize, Vec<Option<usize>>)>,
		stack: &mut Vec<(usize, Vec<Option<usize>>)>,
		pc: usize,
		pos: usize,
		text_len: usize,
		slots: Vec<Option<usize>>,
		visited: &mut [u32],
		epoch: u32,
		track_captures: bool,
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
					let cloned = if track_captures {
						slots.clone()
					} else {
						Vec::new()
					};
					stack.push((b, cloned));
					stack.push((a, slots));
				}
				Inst::Save(slot) => {
					if track_captures && slot < slots.len() {
						slots[slot] = Some(pos);
					}
					stack.push((pc + 1, slots));
				}
				Inst::AnchorStart => {
					if pos == 0 {
						stack.push((pc + 1, slots));
					}
				}
				Inst::AnchorEnd => {
					if pos == text_len {
						stack.push((pc + 1, slots));
					}
				}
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

		let found = self.regex.run(self.text, self.pos, true)?;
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
