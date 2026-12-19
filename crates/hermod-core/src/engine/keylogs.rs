//! Each server's key log, as this account's devices check it.
//!
//! A server logs the keys and device lists it hands out for its
//! accounts, and proves with every directory answer that what it gave is
//! in its log, and that its log only grew since the head this device kept
//! ([`hermod_proto::keylog`]). A server that hands someone a false key
//! has to log it, where the account's own devices can see it.
//!
//! A device keeps, for each server it has looked accounts up on, the key
//! the log's tags are checked with and the newest head it accepted, in
//! the saved lists: every device of the account shares them, and a
//! restart forgets none of them. An answer that does not check out is not
//! used: the lookup counts as failed, as when a server cannot be reached,
//! and the app says so once a day for each account.
//!
//! A log whose head does not follow from the one kept went back: its
//! server may have been restored from a backup, which looks the same as a
//! server that rewrote its past to hide a false key. The app says so once
//! and carries on with the log as it is now, looking the account up again
//! from no head. The keys it pinned for people are kept, so a key that
//! changed with the log's past is still noticed as a change.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use hermod_proto::IdentityInfo;
use hermod_proto::federation::ServerKey;
use hermod_proto::keylog::{KnownLog, LogProblem, LogProof};

use super::{Mic, Out, Session, Speaker};

/// How often the app says it could not check one account's keys.
const TOLD_EVERY: Duration = Duration::from_secs(86_400);

/// What a device asked the directory, for the log's sake.
#[derive(Debug, Default)]
pub(super) struct Asked {
    /// By address: the heads kept of their server's log when they were
    /// looked up, oldest first, one for each lookup not answered yet, at
    /// most [`MOST_ASKED`]. An answer's proof grows from one of them: it
    /// is checked against each in turn, though a newer head came
    /// meanwhile, or the saved lists came back from the server without
    /// it.
    sizes: HashMap<String, Vec<Option<KnownLog>>>,
    /// When the app last said it could not check an account's keys.
    told: HashMap<String, Instant>,
    /// The domains whose log was found to go back: said once each.
    went_back: std::collections::HashSet<String>,
}

/// The most lookups of one account whose heads are kept for their
/// answers. A lookup that is never answered, as when the connection
/// drops, leaves its head here until newer ones push it out.
const MOST_ASKED: usize = 8;

/// What came of checking a directory answer against its server's log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Checked {
    /// It checks out.
    Used,
    /// It does not, and the lookup counts as failed.
    Failed,
    /// The log went back: the account is looked up again.
    Again,
}

/// Said when a directory answer does not check out against the log of
/// the account's server.
pub fn unchecked_text(who: &str, domain: &str) -> String {
    format!("Could not check {who}'s keys against {domain}'s key log. Trying again later.")
}

/// Said when a server's log does not follow from the head kept of it.
pub fn went_back_text(domain: &str) -> String {
    format!(
        "{domain}'s key log changed its past. Its owners may have restored a backup, or it may be showing false keys. Keys you checked before are kept."
    )
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// The size of the head kept of the log of `address`'s server, to send
    /// with a lookup of them. It is remembered for their answer.
    pub(super) fn log_size_for(&mut self, address: &str) -> Option<u64> {
        let domain = self.domain_of(address);
        let kept = self.vault.key_logs.get(&domain).cloned();
        let size = kept.as_ref().map(|k| k.head.size);
        let asked = self.key_logs.sizes.entry(address.to_string()).or_default();
        if asked.len() == MOST_ASKED {
            asked.remove(0);
        }
        asked.push(kept);
        size
    }

    fn domain_of(&self, address: &str) -> String {
        hermod_proto::split_address(address)
            .1
            .unwrap_or(&self.domain)
            .to_lowercase()
    }

    /// Checks a directory answer for `address` against their server's key
    /// log. If it does not check out, the app says so, at most once a day
    /// for an account.
    pub(super) fn log_checks(
        &mut self,
        address: &str,
        identity: &IdentityInfo,
        list: Option<&hermod_proto::SignedDeviceList>,
        log: Option<&LogProof>,
        server_keys: &[ServerKey],
    ) -> (Checked, Vec<Out>) {
        let domain = self.domain_of(address);
        let mut asked = self.key_logs.sizes.remove(address).unwrap_or_default();
        if asked.is_empty() {
            asked.push(None);
        }
        let keys = if domain.eq_ignore_ascii_case(&self.domain) {
            &self.server_keys
        } else {
            server_keys
        };
        // The first head the answer checks out from; failing that, what
        // checking from the oldest gave.
        let mut first = None;
        let mut used = None;
        for (i, known) in asked.iter().enumerate() {
            let checked = match log {
                Some(log) => log.check(&domain, address, identity, list, keys, known.as_ref()),
                None => Err(LogProblem::NotLogged),
            };
            if checked.is_ok() {
                used = Some((i, checked));
                break;
            }
            if first.is_none() {
                first = Some(checked);
            }
        }
        let (i, checked) = used.unwrap_or_else(|| (0, first.expect("one head at least")));
        let known = asked.remove(i);
        if !asked.is_empty() {
            self.key_logs.sizes.insert(address.to_string(), asked);
        }
        match checked {
            Ok(head) => {
                let size = head.head.size;
                if !domain.eq_ignore_ascii_case(&self.domain) {
                    self.log_views
                        .server_keys
                        .insert(domain.clone(), server_keys.to_vec());
                }
                let mut out = self.head_accepted(&domain, head);
                if domain.eq_ignore_ascii_case(&self.domain) {
                    if address == self.address
                        && let Some(log) = log
                    {
                        out.extend(self.own_entry_checked(&log.tag, list));
                    }
                    out.extend(self.own_head_seen(size));
                }
                (Checked::Used, out)
            }
            Err(LogProblem::WentBack) => {
                let size = known.as_ref().map_or(0, |k| k.head.size);
                tracing::warn!(%address, %domain, size, "a server's key log went back");
                self.log_went_back(&domain);
                // Carried on with from no head: the lookup goes again.
                let mut out = Vec::new();
                if self.vault.key_logs.contains_key(&domain) {
                    let gone = domain.clone();
                    out.extend(self.note(move |v| {
                        v.key_logs.remove(&gone);
                    }));
                }
                out.extend(self.lookup(address, true));
                (Checked::Again, out)
            }
            Err(problem) => {
                tracing::warn!(%address, ?problem, "a directory answer is not in its server's key log");
                let now = Instant::now();
                let told = self
                    .key_logs
                    .told
                    .get(address)
                    .is_some_and(|at| now.duration_since(*at) < TOLD_EVERY);
                if !told {
                    self.key_logs.told.insert(address.to_string(), now);
                    let who = self.display(address);
                    self.say(unchecked_text(&who, &domain));
                }
                let mut out = Vec::new();
                if address == self.address {
                    out.extend(self.settle_unknown_lists());
                }
                (Checked::Failed, out)
            }
        }
    }

    /// Says once that `domain`'s log went back.
    pub(super) fn log_went_back(&mut self, domain: &str) {
        if self.key_logs.went_back.insert(domain.to_lowercase()) {
            self.say(went_back_text(domain));
        }
    }

    /// Keeps a head of `domain`'s log that checked out, and makes it the
    /// newest kept if it is.
    pub(super) fn head_accepted(&mut self, domain: &str, head: KnownLog) -> Vec<Out> {
        let size = head.head.size;
        if self
            .vault
            .key_logs
            .get(domain)
            .is_some_and(|kept| kept.head.size >= size)
        {
            return Vec::new();
        }
        let domain = domain.to_string();
        self.note(move |v| {
            if v.key_logs
                .get(&domain)
                .is_none_or(|kept| kept.head.size < size)
            {
                v.key_logs.insert(domain.clone(), head.clone());
            }
        })
    }
}
