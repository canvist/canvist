//! Presence for one room: the `canvist-sync` awareness states of its peers.
//!
//! The relay keeps awareness itself so it can tie each CRDT peer id to the
//! connection that introduced it. A connection may only change states it owns,
//! so one peer cannot move another's caret, and a connection's states are
//! withdrawn when it leaves.

use std::collections::HashMap;

use canvist_crdt::AwarenessDelta;
use canvist_crdt::PeerId as CrdtPeerId;
use canvist_crdt::PeerPresence;
use canvist_crdt::Value;

use super::room::PeerId;

/// The largest encoded awareness entry accepted, in bytes.
pub const MAX_STATE_BYTES: usize = 16 * 1024;
/// Awareness peer ids one connection may introduce per room.
pub const MAX_STATES_PER_PEER: usize = 8;

#[derive(Debug)]
struct Entry {
	clock: u32,
	state: Option<Value>,
	owner: PeerId,
}

/// Every peer's awareness state in a room.
#[derive(Debug, Default)]
pub struct AwarenessTable {
	states: HashMap<CrdtPeerId, Entry>,
}

impl AwarenessTable {
	/// Merge `update` from `owner`, returning the entries that changed, to
	/// broadcast. Entries for peer ids another connection owns, stale clocks,
	/// and oversized states are dropped.
	pub fn apply(&mut self, owner: PeerId, update: AwarenessDelta) -> Option<AwarenessDelta> {
		let mut accepted = Vec::new();

		for (peer_id, entry) in update.entries {
			if self.accepts(owner, peer_id, &entry) {
				self.states.insert(
					peer_id,
					Entry {
						clock: entry.clock,
						state: entry.state.clone(),
						owner,
					},
				);
				accepted.push((peer_id, entry));
			}
		}

		(!accepted.is_empty()).then_some(AwarenessDelta { entries: accepted })
	}

	/// Whether `owner` may set `peer_id`'s state to `entry`: states are bounded
	/// in size and count, owned by the connection that introduced them, and
	/// ordered by monotonic clock (a newer clock wins, and an equal clock may
	/// only withdraw a state).
	fn accepts(&self, owner: PeerId, peer_id: CrdtPeerId, entry: &PeerPresence) -> bool {
		if encoded_entry_size(peer_id, entry) > MAX_STATE_BYTES {
			return false;
		}

		match self.states.get(&peer_id) {
			Some(current) if current.owner != owner => false,
			Some(current) => {
				current.clock < entry.clock
					|| (current.clock == entry.clock
						&& entry.state.is_none()
						&& current.state.is_some())
			}
			None => self.owned_by(owner) < MAX_STATES_PER_PEER,
		}
	}

	fn owned_by(&self, owner: PeerId) -> usize {
		self.states
			.values()
			.filter(|entry| entry.owner == owner)
			.count()
	}

	/// Withdraw every state `owner` introduced, returning the removals to
	/// broadcast.
	pub fn remove_peer(&mut self, owner: PeerId) -> Option<AwarenessDelta> {
		let peers: Vec<CrdtPeerId> = self
			.states
			.iter()
			.filter(|(_, entry)| entry.owner == owner)
			.map(|(peer_id, _)| *peer_id)
			.collect();
		let removed: Vec<(CrdtPeerId, PeerPresence)> = peers
			.into_iter()
			.filter_map(|peer_id| self.states.remove(&peer_id).map(|entry| (peer_id, entry)))
			.filter(|(_, entry)| entry.state.is_some())
			.map(|(peer_id, entry)| {
				(
					peer_id,
					PeerPresence {
						clock: entry.clock.saturating_add(1),
						state: None,
					},
				)
			})
			.collect();

		(!removed.is_empty()).then_some(AwarenessDelta { entries: removed })
	}

	/// Every present state, for a peer that just joined.
	pub fn snapshot(&self) -> Option<AwarenessDelta> {
		let entries: Vec<(CrdtPeerId, PeerPresence)> = self
			.states
			.iter()
			.filter(|(_, entry)| entry.state.is_some())
			.map(|(peer_id, entry)| {
				(
					*peer_id,
					PeerPresence {
						clock: entry.clock,
						state: entry.state.clone(),
					},
				)
			})
			.collect();

		(!entries.is_empty()).then_some(AwarenessDelta { entries })
	}

	/// Whether no states are present.
	#[cfg(test)]
	pub fn is_empty(&self) -> bool {
		self.states.is_empty()
	}
}

fn encoded_entry_size(peer_id: CrdtPeerId, entry: &PeerPresence) -> usize {
	AwarenessDelta {
		entries: vec![(peer_id, entry.clone())],
	}
	.encode()
	.len()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn update(client: u64, clock: u32, state: Option<&str>) -> AwarenessDelta {
		AwarenessDelta {
			entries: vec![(
				CrdtPeerId::new(client).expect("non-zero peer"),
				PeerPresence {
					clock,
					state: state.map(|text| Value::Str(text.to_owned())),
				},
			)],
		}
	}

	#[test]
	fn newer_clocks_win() {
		let mut table = AwarenessTable::default();
		assert!(table.apply(1, update(10, 1, Some("{}"))).is_some());
		assert!(table.apply(1, update(10, 1, Some(r#"{"a":1}"#))).is_none());
		assert!(table.apply(1, update(10, 2, Some(r#"{"a":1}"#))).is_some());
	}

	#[test]
	fn peers_cannot_overwrite_each_other() {
		let mut table = AwarenessTable::default();
		table.apply(1, update(10, 1, Some("{}")));
		assert!(
			table
				.apply(2, update(10, 5, Some(r#"{"evil":true}"#)))
				.is_none()
		);
	}

	#[test]
	fn leaving_withdraws_states() {
		let mut table = AwarenessTable::default();
		table.apply(1, update(10, 3, Some("{}")));
		let removal = table.remove_peer(1).expect("one state");
		assert_eq!(removal.entries.len(), 1);
		assert_eq!(removal.entries[0].0.get(), 10);
		assert_eq!(removal.entries[0].1.clock, 4);
		assert_eq!(removal.entries[0].1.state, None);
		assert!(table.is_empty());
	}

	#[test]
	fn oversized_states_are_dropped() {
		let mut table = AwarenessTable::default();
		let big = "x".repeat(MAX_STATE_BYTES);
		assert!(table.apply(1, update(10, 1, Some(&big))).is_none());
	}
}
