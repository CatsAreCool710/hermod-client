//! This account's own entries in its server's key log.
//!
//! A server that gives someone a false key for this account has to log
//! it under this account's tag, or their device does not take it
//! ([`super::keylogs`]). So this account's devices read their server's
//! log as it grows, and look at every entry under their tag: a key none
//! of them made, or a device list none of them signed, is said at once.
//!
//! The devices keep, in the saved lists that all of them share: their
//! tag, the log's frontier at the size read to, and hashes of the
//! identity keys this account made and of the device lists its devices
//! signed or saw. A device goes on where any of them left off. An
//! account's first device, or one that started over, starts at the log's
//! newest head: its server gives it the frontier there, which it checks
//! against the head.
//!
//! A device reads the log after it logs in, every hour, and whenever a
//! lookup shows a newer head of its server's log. A server that will not
//! give the entries up to a head it signed, or whose entries do not add
//! up to it, is withholding them: that is said once a day. A newest head
//! older than the log read, or of its size with another root, is a log
//! that went back, as a restored backup makes it: that is said once, as
//! for any server's log ([`super::keylogs`]), and the device reads on from
//! the log's newest head.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use hermod_proto::keylog::{Entry, Frontier, TreeHead, device_list_hash, identity_hash};
use hermod_proto::{IdentityInfo, RoomRequest, SignedDeviceList};
use serde::{Deserialize, Serialize};

use super::{Mic, Out, Session, Speaker, room};

/// How often a device reads its server's log, besides when it logs in
/// and when it sees a newer head.
pub(super) const READ_EVERY: Duration = Duration::from_secs(3600);

/// How often a server that withholds its log is said to.
const WITHHOLDING_TOLD_EVERY: Duration = Duration::from_secs(86_400);

/// What this account keeps of its own entries in its server's key log,
/// in the saved lists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct OwnLog {
    /// This account's tag in the log, base64, once a lookup of itself
    /// proved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag: Option<String>,
    /// The log's frontier at the size read to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frontier: Option<Frontier>,
    /// Hashes of the identity keys this account made, base64.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    identities: BTreeSet<String>,
    /// Hashes of the device lists its devices signed or saw, base64.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    lists: BTreeSet<String>,
}

/// What the session knows of reading its own log, besides the saved lists.
#[derive(Debug, Default)]
pub(super) struct Reading {
    /// Entries were asked for and have not come.
    asked: bool,
    /// When the log is read next.
    pub(super) next: Option<tokio::time::Instant>,
    /// Device list entries under this account's tag that no device of it
    /// is known to have signed, by index, with their hashes: a lookup of
    /// the account shows whether its devices signed them.
    unknown_lists: HashMap<u64, Vec<u8>>,
    /// Entries already said, by index.
    told: BTreeSet<u64>,
    /// When withholding was last said.
    withholding_told: Option<Instant>,
}

fn b64(hash: &[u8]) -> String {
    hermod_proto::to_b64(hash)
}

/// Said when the account's server logs a key none of its devices made.
pub fn false_key_text(domain: &str) -> String {
    format!(
        "Your server, {domain}, lists a key for your account that none of your devices made. It may be showing others a false key for you. Compare safety words with your contacts."
    )
}

/// Said when the account's server logs a device list none of its devices
/// signed.
pub fn false_list_text(domain: &str) -> String {
    format!(
        "Your server, {domain}, lists a device list for your account that none of your devices signed. Check Keys and devices, and compare safety words with your contacts."
    )
}

/// Said when the account's server will not show its whole log.
pub fn withholding_text(domain: &str) -> String {
    format!(
        "Your server, {domain}, would not show its whole key log. It may be hiding a false key for you."
    )
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Notes in the saved lists an identity key this account made, so
    /// that its entry in the log is known for its own.
    pub(super) fn made_identity(&mut self, identity: &IdentityInfo) -> Vec<Out> {
        let hash = b64(&identity_hash(identity));
        if self.vault.own_log.identities.contains(&hash) {
            return Vec::new();
        }
        self.note(move |v| {
            v.own_log.identities.insert(hash.clone());
        })
    }

    /// Notes in the saved lists a device list this account's devices
    /// signed or saw.
    pub(super) fn made_list(&mut self, list: &SignedDeviceList) -> Vec<Out> {
        let hash = b64(&device_list_hash(list));
        if self.vault.own_log.lists.contains(&hash) {
            return Vec::new();
        }
        self.note(move |v| {
            v.own_log.lists.insert(hash.clone());
        })
    }

    /// The account starts over: what was logged under its tag before is
    /// not its own any more. It reads on from the log's newest head.
    pub(super) fn own_log_starts_over(&mut self) -> Vec<Out> {
        self.reading_log.unknown_lists.clear();
        self.note(|v| {
            v.own_log.frontier = None;
            v.own_log.identities.clear();
            v.own_log.lists.clear();
        })
    }

    /// Reads on in this account's server's log, unless that is under way
    /// or cannot be done yet. Its tag comes first, from a lookup of the
    /// account itself.
    pub(super) fn read_own_log(&mut self) -> Vec<Out> {
        self.reading_log.next = Some(tokio::time::Instant::now() + READ_EVERY);
        if self.reading_log.asked || !self.vault_loaded || self.challenge.is_none() {
            return Vec::new();
        }
        if self.vault.own_log.tag.is_none() {
            let me = self.address.clone();
            return self.lookup(&me, true).into_iter().collect();
        }
        self.reading_log.asked = true;
        let frontier = self.vault.own_log.frontier.as_ref();
        vec![room(RoomRequest::LogEntries {
            from: frontier.map_or(0, |f| f.size),
            frontier: frontier.is_none(),
        })]
    }

    /// A lookup of this account checked out against its server's log:
    /// its tag is kept, and a device list its devices signed that the log
    /// holds is known for its own.
    pub(super) fn own_entry_checked(
        &mut self,
        tag: &[u8],
        list: Option<&SignedDeviceList>,
    ) -> Vec<Out> {
        let mut out = Vec::new();
        if let (Some(list), Some(identity)) = (list, &self.identity)
            && list.open(&identity.identity_key).is_some()
        {
            out.extend(self.made_list(list));
        }
        let first = self.vault.own_log.tag.is_none();
        if first {
            let tag = b64(tag);
            out.extend(self.note(move |v| {
                v.own_log.tag.get_or_insert_with(|| tag.clone());
            }));
            out.extend(self.read_own_log());
        }
        out.extend(self.settle_unknown_lists());
        out
    }

    /// Device lists the log holds under this account's tag that no device
    /// of it was known to have signed, once a lookup of the account came
    /// back: what it showed of the account's own list is known by now.
    pub(super) fn settle_unknown_lists(&mut self) -> Vec<Out> {
        let unknown = std::mem::take(&mut self.reading_log.unknown_lists);
        for (index, hash) in unknown {
            if !self.vault.own_log.lists.contains(&b64(&hash))
                && self.reading_log.told.insert(index)
            {
                tracing::warn!(
                    index,
                    "the key log holds a device list this account did not sign"
                );
                self.say(false_list_text(&self.domain));
            }
        }
        Vec::new()
    }

    /// The server's answer to [`RoomRequest::LogEntries`].
    pub(super) fn own_log_entries(
        &mut self,
        head: TreeHead,
        from: u64,
        entries: Vec<Vec<u8>>,
        frontier: Option<Frontier>,
    ) -> Vec<Out> {
        self.reading_log.asked = false;
        if !head.holds(&self.domain, &self.server_keys) {
            return self.withholding("its head does not hold");
        }
        let Some(mut read) = self.vault.own_log.frontier.clone() else {
            // The first device: it starts at the newest head.
            return match frontier.and_then(Frontier::checked) {
                Some(frontier) if frontier.matches(&head) => self.note(move |v| {
                    if v.own_log.frontier.is_none() {
                        v.own_log.frontier = Some(frontier.clone());
                    }
                }),
                _ => self.withholding("its frontier is not its head's"),
            };
        };
        if from != read.size {
            // An answer to an older question: the frontier moved on.
            return Vec::new();
        }
        if head.size < read.size || (head.size == read.size && !read.matches(&head)) {
            return self.own_log_went_back(head.size);
        }
        let tag = self
            .vault
            .own_log
            .tag
            .as_deref()
            .and_then(hermod_proto::from_b64);
        let mut out = Vec::new();
        let mut lookup = false;
        for bytes in &entries {
            if read.size == head.size {
                return self.withholding("it gave more entries than its head holds");
            }
            let index = read.size;
            read.push(bytes);
            let Some(entry) = Entry::from_bytes(bytes) else {
                continue;
            };
            if tag.is_none() || entry.tag() != tag.as_deref() {
                continue;
            }
            match entry {
                Entry::Identity { identity, .. } => {
                    if !self.vault.own_log.identities.contains(&b64(&identity))
                        && self.reading_log.told.insert(index)
                    {
                        tracing::warn!(index, "the key log holds a key this account did not make");
                        self.say(false_key_text(&self.domain));
                    }
                }
                Entry::Devices { list, .. } => {
                    if !self.vault.own_log.lists.contains(&b64(&list)) {
                        self.reading_log.unknown_lists.insert(index, list);
                        lookup = true;
                    }
                }
                Entry::Retirement { .. } => lookup = true,
                Entry::Start { .. } | Entry::Proposer { .. } => {}
            }
        }
        if read.size == head.size && !read.matches(&head) {
            return self.withholding("its entries do not add up to its head");
        }
        if read.size < head.size && entries.is_empty() {
            return self.withholding("it gave no entries up to its head");
        }
        let more = read.size < head.size;
        out.extend(self.note(move |v| {
            if v.own_log
                .frontier
                .as_ref()
                .is_some_and(|f| f.size < read.size)
            {
                v.own_log.frontier = Some(read.clone());
            }
        }));
        if lookup {
            let me = self.address.clone();
            out.extend(self.lookup(&me, true));
        }
        if more {
            out.extend(self.read_own_log());
        }
        out
    }

    /// A head of this account's server's log was seen, in a lookup or a
    /// mark: newer than the log read, it is read on.
    pub(super) fn own_head_seen(&mut self, size: u64) -> Vec<Out> {
        if self
            .vault
            .own_log
            .frontier
            .as_ref()
            .is_some_and(|f| f.size < size)
        {
            self.read_own_log()
        } else {
            Vec::new()
        }
    }

    /// The server's newest head is older than the log read, or of its
    /// size with another root: its log went back. As for any log that
    /// does, the app says so once and carries on: it reads on from the
    /// log's newest head, from the frontier its server gives there.
    fn own_log_went_back(&mut self, size: u64) -> Vec<Out> {
        tracing::warn!(size, "this account's server's key log went back");
        let domain = self.domain.clone();
        self.log_went_back(&domain);
        self.reading_log.unknown_lists.clear();
        let mut out = self.note(|v| v.own_log.frontier = None);
        out.extend(self.read_own_log());
        out
    }

    fn withholding(&mut self, why: &str) -> Vec<Out> {
        tracing::warn!(why, "the server would not show its whole key log");
        let now = Instant::now();
        if self
            .reading_log
            .withholding_told
            .is_none_or(|at| now.duration_since(at) >= WITHHOLDING_TOLD_EVERY)
        {
            self.reading_log.withholding_told = Some(now);
            self.say(withholding_text(&self.domain));
        }
        Vec::new()
    }
}
