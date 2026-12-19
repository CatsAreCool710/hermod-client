//! Comparing key logs with the other members of a conversation.
//!
//! A server can show Kim one log, where Kim's key is real, and Bo another,
//! where it is false: each checks out on its own. So each device puts the
//! newest heads it has of key logs in its epoch marks, the server that
//! hosts the room's first, then the servers of most of the room's members.
//! A device that reads a mark compares each head it can check with its own
//! newest head of that log:
//!
//! - the same size and another root: the server signed two logs, a split
//!   view, and the two heads prove it;
//! - another size: it asks its own server, which asks the other server if
//!   the log is not its own, for the log's newest head and a consistency
//!   proof from each of the two sizes to it. A proof that fails, or a
//!   newest head smaller than one the server signed, is a split view. If
//!   both check out, a newer head is kept as the newest.
//!
//! A split view is said once in the conversation where it was found, and
//! nothing is sent there until the app starts again: someone there may
//! have been given a false key.

use std::collections::{HashMap, HashSet};

use hermod_proto::federation::ServerKey;
use hermod_proto::keylog::{KnownLog, TreeHead, consistent};
use hermod_proto::{RoomRequest, Target};

use super::{Mic, Out, Session, Speaker, room};

/// A member's head of a log asked about: the room it was seen in, whose it
/// is, the head this device kept when it asked, and theirs.
type Waiting = (String, String, TreeHead, TreeHead);

/// What the session knows of comparing key logs with other members.
#[derive(Debug, Default)]
pub(super) struct Views {
    /// The keys each other server publishes, by domain, as the last
    /// directory answer for one of its accounts carried them.
    pub(super) server_keys: HashMap<String, Vec<ServerKey>>,
    /// Heads of other members asked about, by domain and the two sizes:
    /// where they were seen, whose they were, and the two heads.
    asked: HashMap<(String, u64, u64), Vec<Waiting>>,
    /// Rooms where a member was shown another key log, with its domain:
    /// nothing is sent there.
    pub(super) split: HashMap<String, String>,
    /// Splits said, by room and domain.
    told: HashSet<(String, String)>,
}

/// What a member's head says against the one kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Against {
    /// The same head.
    Same,
    /// The same size and another root: two logs.
    Split,
    /// Another size: the server is asked whether both are of one log.
    Ask,
}

/// Compares a member's head of a log with this device's.
pub(super) fn against(kept: &TreeHead, theirs: &TreeHead) -> Against {
    if kept.size != theirs.size {
        Against::Ask
    } else if kept.root == theirs.root {
        Against::Same
    } else {
        Against::Split
    }
}

/// Whether two heads of a log, `a` and `b`, are of the one log whose
/// newest head is `newest`, by the proofs from each to it.
pub(super) fn one_log(
    a: &TreeHead,
    b: &TreeHead,
    newest: &TreeHead,
    proofs: &[Vec<Vec<u8>>],
) -> bool {
    let [to_a, to_b] = proofs else {
        return false;
    };
    newest.size >= a.size.max(b.size) && consistent(a, newest, to_a) && consistent(b, newest, to_b)
}

/// Said when members of a conversation were shown different key logs.
pub fn split_view_text(domain: &str, who: &str, to: &Target, name: &str) -> String {
    let _ = to;
    format!(
        "{domain} showed you and {who} different key logs. Someone may have been given a false key. Messages to {name} are held until this is resolved."
    )
}

/// Why nothing is sent to a conversation where a split view was found.
pub(super) const SPLIT_VIEW_WHY: &str =
    "a server showed people there different key logs, and someone may have been given a false key";

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// The heads of key logs this device puts in its marks in room `id`:
    /// of the server that hosts it, then of its members' servers, the
    /// server most of them are on first. Only heads it kept.
    pub(super) fn mark_heads(&mut self, id: &str) -> Vec<TreeHead> {
        let host = self
            .rooms
            .get(id)
            .map(|r| r.hub.clone().unwrap_or_else(|| self.domain.clone()));
        let mut counts: HashMap<String, usize> = HashMap::new();
        for member in self.keys.members(id) {
            if let (_, Some(domain)) = hermod_proto::split_address(&member.address) {
                *counts.entry(domain.to_lowercase()).or_default() += 1;
            }
        }
        let mut domains: Vec<(String, usize)> = counts.into_iter().collect();
        domains.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut order: Vec<String> = host.into_iter().map(|h| h.to_lowercase()).collect();
        for (domain, _) in domains {
            if !order.contains(&domain) {
                order.push(domain);
            }
        }
        order
            .iter()
            .filter_map(|d| self.vault.key_logs.get(d).map(|k| k.head.clone()))
            .take(hermod_proto::keylog::MAX_MARK_HEADS)
            .collect()
    }

    /// The keys `domain` publishes, as this device knows them.
    pub(super) fn keys_of(&self, domain: &str) -> Option<&[ServerKey]> {
        if domain.eq_ignore_ascii_case(&self.domain) {
            Some(&self.server_keys)
        } else {
            self.log_views.server_keys.get(domain).map(Vec::as_slice)
        }
    }

    /// `who`, a member of room `id`, has `heads` of key logs: each is
    /// compared with this device's.
    pub(super) fn heads_seen(&mut self, id: &str, who: &str, heads: Vec<TreeHead>) -> Vec<Out> {
        let mut out = Vec::new();
        for head in heads {
            let domain = head.domain.to_lowercase();
            let Some(keys) = self.keys_of(&domain) else {
                continue;
            };
            if !head.holds(&domain, keys) {
                continue;
            }
            let Some(kept) = self.vault.key_logs.get(&domain).map(|k| k.head.clone()) else {
                continue;
            };
            match against(&kept, &head) {
                Against::Same => {}
                Against::Split => self.split_view(id, who, &domain),
                Against::Ask => {
                    let sizes = (kept.size, head.size);
                    let key = (domain.clone(), sizes.0, sizes.1);
                    let first = !self.log_views.asked.contains_key(&key);
                    self.log_views.asked.entry(key).or_default().push((
                        id.to_string(),
                        who.to_string(),
                        kept,
                        head,
                    ));
                    if first {
                        out.push(room(RoomRequest::LogConsistency {
                            domain,
                            sizes: vec![sizes.0, sizes.1],
                        }));
                    }
                }
            }
        }
        out
    }

    /// The server's answer to [`RoomRequest::LogConsistency`].
    pub(super) fn log_consistency(
        &mut self,
        domain: String,
        sizes: Vec<u64>,
        head: Option<TreeHead>,
        proofs: Vec<Vec<Vec<u8>>>,
    ) -> Vec<Out> {
        let domain = domain.to_lowercase();
        let [mine, theirs] = sizes[..] else {
            return Vec::new();
        };
        let Some(waiting) = self.log_views.asked.remove(&(domain.clone(), mine, theirs)) else {
            return Vec::new();
        };
        let Some(kept) = self.vault.key_logs.get(&domain).cloned() else {
            return Vec::new();
        };
        // A server that could not be asked, or whose head does not hold,
        // shows nothing either way.
        let Some(newest) = head.filter(|h| {
            self.keys_of(&domain)
                .is_some_and(|keys| h.holds(&domain, keys))
        }) else {
            return Vec::new();
        };
        // Each is judged from the head this device kept when it asked:
        // the head it keeps may have grown meanwhile, from lookups.
        let mut out = Vec::new();
        let mut grew = false;
        for (id, who, asked_from, theirs) in waiting {
            if !one_log(&asked_from, &theirs, &newest, &proofs) {
                tracing::warn!(%domain, mine, theirs = theirs.size, "two heads of a key log are not of one log");
                self.split_view(&id, &who, &domain);
            } else if asked_from == kept.head {
                grew = true;
            }
        }
        // The newest head is kept only if it grew from the head kept now:
        // the proofs are from the head asked from.
        if grew && newest.size > kept.head.size {
            let size = newest.size;
            let known = KnownLog {
                vrf_key: kept.vrf_key.clone(),
                head: newest,
            };
            let at = domain.clone();
            out.extend(self.note(move |v| {
                if v.key_logs.get(&at).is_some_and(|k| k.head.size < size) {
                    v.key_logs.insert(at.clone(), known.clone());
                }
            }));
            if domain.eq_ignore_ascii_case(&self.domain) {
                out.extend(self.own_head_seen(size));
            }
        }
        out
    }

    /// `who`, a member of room `id`, was shown another log of `domain`.
    fn split_view(&mut self, id: &str, who: &str, domain: &str) {
        tracing::warn!(%domain, "a member was shown another key log");
        self.log_views
            .split
            .insert(id.to_string(), domain.to_string());
        if !self
            .log_views
            .told
            .insert((id.to_string(), domain.to_string()))
        {
            return;
        }
        let Some(to) = self.rooms.get(id).map(|r| r.conversation.clone()) else {
            return;
        };
        let name = self.said_name(&to);
        let who = self.display(who);
        self.say(split_view_text(domain, &who, &to, &name));
    }
}

#[cfg(test)]
mod tests {
    use hermod_proto::keylog::Log;

    use super::*;

    fn head(log: &Log) -> TreeHead {
        log.head("example.org", 5, "k1", |_| vec![0; 64])
    }

    fn log_of(entries: &[&[u8]]) -> Log {
        let mut log = Log::default();
        for entry in entries {
            log.push(entry.to_vec());
        }
        log
    }

    #[test]
    fn heads_of_one_size_agree_only_with_one_root() {
        let a = head(&log_of(&[b"start", b"kim", b"rae"]));
        let b = head(&log_of(&[b"start", b"kim", b"false rae"]));
        let shorter = head(&log_of(&[b"start", b"kim"]));
        assert_eq!(against(&a, &a.clone()), Against::Same);
        assert_eq!(against(&a, &b), Against::Split);
        assert_eq!(against(&a, &shorter), Against::Ask);
    }

    /// Two heads of other sizes are of one log only if the server proves
    /// both grew into its newest head; a head of another log does not.
    #[test]
    fn heads_of_other_sizes_are_of_one_log_only_by_proof() {
        let mut log = log_of(&[b"start", b"kim"]);
        let two = head(&log);
        log.push(b"sam".to_vec());
        let three = head(&log);
        log.push(b"rae".to_vec());
        let newest = head(&log);
        let proofs = vec![log.consistency(2).unwrap(), log.consistency(3).unwrap()];
        assert!(one_log(&two, &three, &newest, &proofs));

        // A head of size 3 of another log: the proofs are of this one.
        let other = head(&log_of(&[b"start", b"kim", b"false sam"]));
        assert!(!one_log(&two, &other, &newest, &proofs));
        // A newest head smaller than a head the server signed.
        assert!(!one_log(&two, &newest, &three, &proofs));
        // Proofs missing.
        assert!(!one_log(&two, &three, &newest, &proofs[..1]));
    }
}
