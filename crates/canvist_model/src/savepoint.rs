//! Savepoints: return a document to an earlier state without a trace.
//!
//! Undoing steps with their inverses restores the content but not the
//! bookkeeping: the version counter and block revisions keep counting up,
//! and allocated ids stay used. Layout caches key on revisions, so a dry run
//! ("could this command run?") that left them bumped would force relayout
//! on every toolbar refresh. A savepoint records what it needs to restore
//! all of it, which makes dry runs and all-or-nothing command chains free
//! of side effects.

use crate::BlockId;
use crate::Document;
use crate::IdGenerator;
use crate::Step;
use crate::StepError;

/// A point a document can roll back to exactly. Every savepoint must be
/// passed to [`Document::rollback_to`] or [`Document::release`]; until then
/// the document records the inverse of every step.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "a savepoint must be rolled back to or released"]
pub struct Savepoint {
	depth: usize,
}

/// What one open savepoint needs to restore.
#[derive(Clone, Debug)]
pub(crate) struct SavepointLog {
	version: u64,
	ids: IdGenerator,
	/// Recorded `(block_id, rev)` snapshots before each step, replayed in
	/// reverse on rollback so the earliest recorded revision wins without
	/// hashing or map monomorphization.
	revs: Vec<(BlockId, u32)>,
	/// Inverses of the steps applied since, in application order.
	inverses: Vec<Step>,
}

impl SavepointLog {
	/// Fold a nested savepoint that is being kept into this one.
	fn absorb(&mut self, inner: Self) {
		self.inverses.extend(inner.inverses);
		self.revs.extend(inner.revs);
	}
}

impl Document {
	/// Open a savepoint. Savepoints nest; an outer rollback also reverts the
	/// changes of inner savepoints that were released.
	pub fn savepoint(&mut self) -> Savepoint {
		self.savepoints.push(SavepointLog {
			version: self.version(),
			ids: self.ids().clone(),
			revs: Vec::new(),
			inverses: Vec::new(),
		});

		Savepoint {
			depth: self.savepoints.len() - 1,
		}
	}

	/// Revert every step since `savepoint` and restore the version, block
	/// revisions, and id allocation it saw, closing it and any savepoints
	/// opened after it.
	#[allow(
		clippy::needless_pass_by_value,
		reason = "taking the savepoint by value stops it being used twice"
	)]
	pub fn rollback_to(&mut self, savepoint: Savepoint) -> Result<(), StepError> {
		let Savepoint { depth } = savepoint;
		self.collapse_into(depth);
		let Some(log) = self.savepoints.pop() else {
			return Ok(());
		};
		// Reverting must not be recorded by the enclosing savepoints: the
		// steps it reverts never reached them.
		let enclosing = std::mem::take(&mut self.savepoints);
		let reverted = log
			.inverses
			.into_iter()
			.rev()
			.try_for_each(|inverse| inverse.apply(self).map(drop));
		self.savepoints = enclosing;
		reverted?;

		// Replay in reverse so the earliest revision recorded after the
		// savepoint is the final value restored for each block.
		for (id, rev) in log.revs.into_iter().rev() {
			self.set_rev(id, rev);
		}

		self.restore_counters(log.version, log.ids);
		Ok(())
	}

	/// Keep every change since `savepoint` and close it (and any savepoints
	/// opened after it). An enclosing savepoint can still revert them.
	#[allow(
		clippy::needless_pass_by_value,
		reason = "taking the savepoint by value stops it being used twice"
	)]
	pub fn release(&mut self, savepoint: Savepoint) {
		let Savepoint { depth } = savepoint;
		self.collapse_into(depth);
		let Some(log) = self.savepoints.pop() else {
			return;
		};

		if let Some(outer) = self.savepoints.last_mut() {
			outer.absorb(log);
		}
	}

	/// Merge savepoints nested deeper than `depth` into the one at `depth`.
	fn collapse_into(&mut self, depth: usize) {
		while self.savepoints.len() > depth + 1 {
			let Some(inner) = self.savepoints.pop() else {
				return;
			};

			if let Some(outer) = self.savepoints.last_mut() {
				outer.absorb(inner);
			}
		}
	}

	/// Remember the revisions of the blocks `step` may change or remove.
	pub(crate) fn record_before(&mut self, step: &Step) {
		if self.savepoints.is_empty() {
			return;
		}

		match step {
			Step::InsertInline { block, .. }
			| Step::RemoveInline { block, .. }
			| Step::AddMark { block, .. }
			| Step::RemoveMark { block, .. }
			| Step::RestoreMarks { block, .. }
			| Step::SetBlock { block, .. }
			| Step::Split { block, .. } => {
				if let Some(rev) = self.block(*block).map(crate::Block::rev)
					&& let Some(log) = self.savepoints.last_mut()
				{
					log.revs.push((*block, rev));
				}
			}
			Step::Join { block, next } => {
				let first = self.block(*block).map(|b| (*block, b.rev()));
				let second = self.block(*next).map(|b| (*next, b.rev()));

				if let Some(log) = self.savepoints.last_mut() {
					if let Some(entry) = first {
						log.revs.push(entry);
					}
					if let Some(entry) = second {
						log.revs.push(entry);
					}
				}
			}
			Step::RemoveBlocks {
				parent,
				index,
				count,
			} => {
				let revs = self.removed_subtree_revs(*parent, *index, *count);

				if let Some(log) = self.savepoints.last_mut() {
					log.revs.extend(revs);
				}
			}
			Step::InsertBlocks { .. } | Step::MoveBlocks { .. } => {}
		}
	}

	/// Log the inverse of a step that just applied.
	pub(crate) fn record_inverse(&mut self, inverse: &Step) {
		if let Some(log) = self.savepoints.last_mut() {
			log.inverses.push(inverse.clone());
		}
	}

	/// Collect `(id, rev)` for every block in the removed subtrees by walking
	/// child ids directly, without deep-cloning `BlockTree`s.
	fn removed_subtree_revs(
		&self,
		parent: Option<BlockId>,
		index: usize,
		count: usize,
	) -> Vec<(BlockId, u32)> {
		let children = self.children(parent);
		let Some(roots) = children.get(index..index.saturating_add(count)) else {
			return Vec::new();
		};
		let mut stack: Vec<BlockId> = roots.to_vec();
		let mut revs = Vec::with_capacity(roots.len());

		while let Some(id) = stack.pop() {
			let Some(block) = self.block(id) else {
				continue;
			};
			revs.push((id, block.rev()));
			stack.extend_from_slice(block.children());
		}

		revs
	}
}
