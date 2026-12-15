//! Changes to a conversation's encrypted group: who carries them out,
//! and on whose word.
//!
//! The server orders a room. When a change to its group is due (a guest
//! pass that ended, a kick, rules that ban more, an account's new list
//! of devices, a device that left, an account its server closed, fresh
//! keys) the server says so in a `due`, with the signed backing that
//! calls for it, and asks one connection in the room to carry it out
//! (`carry`). That device checks the backing itself and makes one
//! commit for the dues it was given, with the backing of each place it
//! takes out in the commit's authenticated data. Every other member
//! checks the same backing when the commit comes, and a removal not
//! called for by it is reported ([`Session::audit_removals`]).
//!
//! Some changes need no due: what every member can check alone from
//! the directory, the channel's rules and its own record of the joins
//! it saw. An account's newest device list, its server's closure of
//! it, a ban in the rules, and a join this device turned down each take
//! their places out with that as backing, from whichever device notices
//! first ([`Session::removals_backed`]).
//!
//! What only the app can tell is checked here ([`Checks`]): that the
//! rules at that version ban the account, that a kick's signer is on
//! the channel's staff above the account, that a guest was not kept,
//! that a device list is as new as any seen, that a closure is signed by
//! the account's own server, and that this account turned the same join
//! down.

use std::collections::{HashMap, HashSet};

use hermod_e2ee::Member;
use hermod_proto::due::{
    ActionKind, Backing, ChannelAction, CommitBacking, Due, MOST_REMOVALS, Removal,
    ServerAccountClosure,
};
use hermod_proto::federation::ServerKey;
use hermod_proto::moderation::{Admin, Policy};
use hermod_proto::{RoomRequest, same_address, split_address};

use super::{Mic, Out, Session, Speaker, Target, joins, room};

/// Most reasons kept for accounts taken out of groups and not said yet.
const MOST_OUT_WHY: usize = 256;

/// Why an account was taken out of a room's group, for what the app says
/// when it is gone (`Session::out_why`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum OutWhy {
    /// Its guest pass ended.
    GuestEnded,
    /// One of the channel's staff kicked it: their address.
    Kicked { by: String },
    /// Its own server closed it: the server's domain.
    Closed { domain: String },
}

/// Most kicks remembered for one room. Each is a signed action, kept
/// in the account's vault for as long as a ticket made before it can
/// last.
const MOST_KICKS_KEPT: usize = 64;

/// Most rooms whose dues wait on this device at once: a server that
/// names one room after another fills nothing.
const MOST_ROOMS_WAITING: usize = 256;

/// Most dues one room keeps waiting on this device.
const MOST_DUES_WAITING: usize = 256;

/// What the app checks of a removal's backing once its signatures
/// check out ([`hermod_e2ee::Verdict::Check`]), from what this device
/// knows of one room, taken before the group is changed.
pub(super) struct Checks {
    room: String,
    staff: Vec<Admin>,
    rules: Option<Policy>,
    /// This server's domain, and the keys it sent at login.
    domain: String,
    server_keys: Vec<ServerKey>,
    /// Other servers' keys, as their directory entries carried them.
    domain_keys: HashMap<String, Vec<ServerKey>>,
    refused: HashSet<joins::Refused>,
    /// The newest device list version seen of each account, by its
    /// address and identity key.
    lists: HashMap<(String, Vec<u8>), u64>,
    /// The identity key this device holds for each account now: its
    /// own, or the one its directory entry gave. A device list counts
    /// only under it, so a list under the new key takes out the places
    /// of the old one after the account changed its keys.
    held: HashMap<String, Vec<u8>>,
    /// For a guest whose pass ended: the rooms the channel was in, the
    /// identity keys known for each account, and who came back since.
    rooms: Vec<String>,
    keys: HashMap<String, Vec<Vec<u8>>>,
    rejoined: Vec<(String, u64)>,
    now: u64,
}

impl Checks {
    /// Whether `backing` calls for taking out `m`, by what only the app
    /// knows. The signatures, room, group and member were checked
    /// already.
    pub(super) fn holds(&self, m: &Member, backing: &Backing) -> bool {
        let level = |address: &str| {
            self.staff
                .iter()
                .find(|a| same_address(&a.address, address))
                .map(|a| a.level)
        };
        match backing {
            Backing::Rules { version } => self
                .rules
                .as_ref()
                .is_some_and(|r| r.version >= *version && !r.allows(&m.address)),
            Backing::Kick { action } => {
                let Some(a) = action.open(&self.room) else {
                    return false;
                };
                let signer = self.staff.iter().find(|s| s.key == action.by);
                signer.is_some_and(|s| level(&a.account).is_none_or(|l| s.level > l))
            }
            Backing::GuestEnded { accept } => {
                let account = hermod_proto::account_key(&accept.address);
                level(&accept.address).is_none()
                    && super::passes::pass_is_over(
                        accept,
                        &self.rooms,
                        self.keys.get(&account).map_or(&[][..], Vec::as_slice),
                        (self.rules.as_ref(), &self.rejoined),
                        self.now,
                    )
            }
            Backing::Devices { list, .. } => {
                let account = hermod_proto::account_key(&m.address);
                let Some(key) = self.held.get(&account) else {
                    return false;
                };
                let Some(opened) = list
                    .open(key)
                    .filter(|l| hermod_proto::account_key(&l.address) == account)
                else {
                    return false;
                };
                let seen = self
                    .lists
                    .get(&(account, key.clone()))
                    .copied()
                    .unwrap_or(0);
                opened.version >= seen
                    && (m.identity_key != *key || !opened.has(&m.device, &m.device_key))
            }
            Backing::Closed { closure } => self.closure_holds(closure),
            Backing::Refused => self.refused.contains(&joins::refused(m)),
            // e2ee judges these alone.
            Backing::Left { .. } | Backing::Idle { .. } => false,
        }
    }

    /// Whether `closure` is signed by a key of the account's own server.
    fn closure_holds(&self, closure: &ServerAccountClosure) -> bool {
        let Some(domain) = split_address(&closure.account).1 else {
            return false;
        };
        let keys = if hermod_proto::same_domain(domain, &self.domain) {
            &self.server_keys
        } else {
            match self.domain_keys.get(&domain.to_ascii_lowercase()) {
                Some(keys) => keys,
                None => return false,
            }
        };
        closure.holds(domain, keys)
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// What this device knows of room `id` for checking backing, about
    /// its group's members and the accounts at `also`.
    pub(super) fn checks(&mut self, id: &str, also: &[&Member]) -> Checks {
        let staff = match self.rooms.get(id).map(|r| &r.conversation) {
            Some(Target::Channel(name)) => self.channel_admins(name),
            _ => Vec::new(),
        };
        let members = self.keys.members(id);
        let mut lists = HashMap::new();
        let mut keys = HashMap::new();
        let mut held = HashMap::new();
        for m in members.iter().chain(also.iter().copied()) {
            let account = hermod_proto::account_key(&m.address);
            if let Some(key) = self.held_key(&m.address) {
                let seen = self.member_list_seen(&m.address, &key).max(
                    self.vault
                        .device_lists
                        .get(&m.address)
                        .copied()
                        .unwrap_or(0),
                );
                lists.insert((account.clone(), key.clone()), seen);
                held.insert(account.clone(), key);
            }
            keys.entry(account)
                .or_insert_with(|| self.identity_keys(&m.address));
        }
        Checks {
            room: id.to_string(),
            staff,
            rules: self.channel_rules(id),
            domain: self.domain.clone(),
            server_keys: self.server_keys.clone(),
            domain_keys: self.domain_keys.clone(),
            refused: self.refused_in(id),
            lists,
            held,
            rooms: self.rooms_back(id),
            keys,
            rejoined: self.kept.rejoined.get(id).cloned().unwrap_or_default(),
            now: super::unix_now(),
        }
    }

    /// The server says change `n` is due in room `id`: this device
    /// carries it out if asked to (`carry`), or learns why someone
    /// left, once the change is made.
    pub(super) fn due_arrived(&mut self, id: &str, n: u64, carry: bool, due: Due) -> Vec<Out> {
        if !self.rooms.contains_key(id) {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Due::Kicked { action } = &due {
            out.extend(self.remember_kick(id, action));
        }
        if !carry {
            out.extend(self.due_told(id, due));
            return out;
        }
        // History for a joiner is handed, not committed.
        if let Due::History { .. } = due {
            out.extend(self.hand_history(id, n, due));
            return out;
        }
        if !self.dues.contains_key(id) && self.dues.len() >= MOST_ROOMS_WAITING {
            return out;
        }
        let waiting = self.dues.entry(id.to_string()).or_default();
        if waiting.len() >= MOST_DUES_WAITING && !waiting.contains_key(&n) {
            return out;
        }
        waiting.insert(n, due);
        out.extend(self.carry(id));
        out
    }

    /// A change made by someone else, which the room's apps say
    /// something of: who was put out, and why.
    fn due_told(&mut self, id: &str, due: Due) -> Vec<Out> {
        match due {
            Due::GuestEnded { account, accept } => {
                self.guests_ended(id, vec![account], vec![*accept]);
            }
            Due::Kicked { .. } | Due::Banned { .. } | Due::Closed { .. } => {
                self.lists_changed();
            }
            _ => {}
        }
        Vec::new()
    }

    /// Carries out the dues waiting on this device in room `id`, in one
    /// commit, once its group is ready and no change of its own waits.
    /// A due that needs what this device has not fetched yet (rules of
    /// a later version, another server's keys) waits for it.
    pub(super) fn carry(&mut self, id: &str) -> Vec<Out> {
        let Some(waiting) = self.dues.get(id).filter(|w| !w.is_empty()) else {
            return Vec::new();
        };
        if !self.keys.is_ready(id) || self.keys.is_waiting(id) {
            tracing::debug!(
                room = %id,
                ready = self.keys.is_ready(id),
                "dues wait for the group"
            );
            return Vec::new();
        }
        let Some(key) = self.rooms.get(id).map(|r| r.key.clone()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let rules_version = self.channel_rules(id).map_or(0, |r| r.version);
        let mut now = Vec::new();
        let mut look_up = Vec::new();
        for (n, due) in waiting {
            match due {
                Due::Banned { version } if *version > rules_version => continue,
                Due::Closed { closure } => {
                    let domain = split_address(&closure.account).1.unwrap_or_default();
                    if !hermod_proto::same_domain(domain, &self.domain)
                        && !self.domain_keys.contains_key(&domain.to_ascii_lowercase())
                    {
                        look_up.push(closure.account.clone());
                        continue;
                    }
                }
                _ => {}
            }
            now.push((*n, due.clone()));
        }
        for address in look_up {
            if self.refreshing.insert(address.clone()) {
                out.extend(self.lookup(&address, true));
            }
        }
        if now.is_empty() {
            return out;
        }
        let checks = self.checks(id, &[]);
        let carried = match self.keys.carry(&key, &now, &|m, b| checks.holds(m, b)) {
            Ok(carried) => carried,
            Err(e) => {
                self.group_failed(id, e);
                return out;
            }
        };
        let waiting = self.dues.entry(id.to_string()).or_default();
        for (n, reason) in carried.refused {
            waiting.remove(&n);
            tracing::debug!(room = %id, due = n, ?reason, "refused to carry a due");
            out.push(room(RoomRequest::DueRefused {
                room: id.to_string(),
                id: n,
                reason,
            }));
        }
        for n in &carried.dues {
            waiting.remove(n);
        }
        // What is not here any more needs nothing more: the server asks
        // again, or another device, if the commit does not go through.
        let rules = now
            .iter()
            .filter(|(_, d)| *d == Due::Rules)
            .map(|(n, _)| *n);
        for n in rules.collect::<Vec<_>>() {
            waiting.remove(&n);
        }
        if waiting.is_empty() {
            self.dues.remove(id);
        }
        if let Some(commit) = carried.commit {
            for (n, due) in &now {
                if !carried.dues.contains(n) {
                    continue;
                }
                let backing = match due {
                    Due::GuestEnded { accept, .. } => Backing::GuestEnded {
                        accept: accept.clone(),
                    },
                    Due::Kicked { action } => Backing::Kick {
                        action: action.clone(),
                    },
                    Due::Closed { closure } => Backing::Closed {
                        closure: closure.clone(),
                    },
                    _ => continue,
                };
                self.note_out_why(id, &backing);
            }
            out.extend(Self::commit_carrying(id, commit, carried.dues));
        }
        out
    }

    /// Whether judging `backing` in room `id` waits for what this device
    /// has not fetched yet: rules as new as it names, or the keys of the
    /// server that closed an account. Gives what asking for it sends.
    pub(super) fn judge_later(&mut self, id: &str, backing: &Backing) -> Option<Vec<Out>> {
        match backing {
            Backing::Rules { version } => {
                let have = self.channel_rules(id).map_or(0, |r| r.version);
                (*version > have).then(Vec::new)
            }
            Backing::Closed { closure } => {
                let domain = split_address(&closure.account).1?;
                if hermod_proto::same_domain(domain, &self.domain)
                    || self.domain_keys.contains_key(&domain.to_ascii_lowercase())
                {
                    return None;
                }
                let address = closure.account.clone();
                Some(if self.refreshing.insert(address.clone()) {
                    self.lookup(&address, true).into_iter().collect()
                } else {
                    Vec::new()
                })
            }
            _ => None,
        }
    }

    /// Notes why `backing` takes an account out of room `id`'s group,
    /// for what is said once it is gone: a guest pass that ended, a kick
    /// by one of the channel's staff, or a closure by the account's own
    /// server. Other backing says nothing more than that they left.
    pub(super) fn note_out_why(&mut self, id: &str, backing: &Backing) {
        let (account, why) = match backing {
            Backing::GuestEnded { accept } => (accept.address.clone(), OutWhy::GuestEnded),
            Backing::Kick { action } => {
                let Some(a) = action.open(id) else {
                    return;
                };
                let staff = match self.rooms.get(id).map(|r| &r.conversation) {
                    Some(Target::Channel(name)) => self.channel_admins(name),
                    _ => return,
                };
                let Some(by) = staff.iter().find(|s| s.key == action.by) else {
                    return;
                };
                (
                    a.account.clone(),
                    OutWhy::Kicked {
                        by: by.address.clone(),
                    },
                )
            }
            Backing::Closed { closure } => {
                let Some(domain) = split_address(&closure.account).1 else {
                    return;
                };
                (
                    closure.account.clone(),
                    OutWhy::Closed {
                        domain: domain.to_ascii_lowercase(),
                    },
                )
            }
            _ => return,
        };
        if self.out_why.len() >= MOST_OUT_WHY {
            self.out_why.clear();
        }
        self.out_why
            .insert((id.to_string(), hermod_proto::account_key(&account)), why);
    }

    /// Notes why the removals other devices made in room `id`, and this
    /// device can see called for, took their accounts out
    /// ([`Self::note_out_why`]).
    pub(super) fn note_removals_why(&mut self, id: &str) {
        self.removals.extend(self.keys.take_removals());
        let theirs: Vec<(Member, Backing, hermod_e2ee::Verdict)> = self
            .removals
            .iter()
            .filter(|r| r.room == id)
            .filter_map(|r| Some((r.target.clone(), r.backing.clone()?, r.verdict)))
            .collect();
        for (target, backing, verdict) in theirs {
            let called = match verdict {
                hermod_e2ee::Verdict::Called => true,
                hermod_e2ee::Verdict::Check => self.checks(id, &[&target]).holds(&target, &backing),
                _ => false,
            };
            if called {
                self.note_out_why(id, &backing);
            }
        }
    }

    /// The places in room `id`'s group that what every member can check
    /// alone calls to take out, each with its backing: a device not on
    /// its account's newest signed list, an account its own server
    /// closed, an account the channel's rules ban, and, in an
    /// invite-only channel, a join this account turned down.
    pub(super) fn removals_backed(&mut self, id: &str) -> Vec<Removal> {
        let members = self.keys.members(id);
        let rules = self.channel_rules(id);
        let refused = self.refused_in(id);
        let mut out = Vec::new();
        for m in &members {
            if out.len() >= MOST_REMOVALS {
                break;
            }
            let backing = if !refused.is_empty() && refused.contains(&joins::refused(m)) {
                Some(Backing::Refused)
            } else if let Some(closure) = self.closures.get(&hermod_proto::account_key(&m.address))
            {
                Some(Backing::Closed {
                    closure: closure.clone(),
                })
            } else if let Some(r) = rules.as_ref().filter(|r| !r.allows(&m.address)) {
                Some(Backing::Rules { version: r.version })
            } else {
                self.off_list(m)
            };
            if let Some(backing) = backing {
                out.push(Removal {
                    leaf: m.leaf,
                    backing,
                });
            }
        }
        out
    }

    /// The identity key this device holds for the account at
    /// `address`: this account's own, or the one the directory gave.
    fn held_key(&self, address: &str) -> Option<Vec<u8>> {
        if same_address(address, &self.address) {
            return self.identity.as_ref().map(|i| i.identity_key.clone());
        }
        let listing = self.directory.get(address)?;
        Some(listing.identity.as_ref()?.identity_key.clone())
    }

    /// The newest signed list of `m`'s account, under the identity key
    /// this device holds for it, if `m` is not on it: this account's own,
    /// or one the directory gave. A place under an older key of the
    /// account is not, after a change of keys. Not while the account is
    /// being looked up again: a device the directory did not list may be
    /// one the account just added.
    fn off_list(&self, m: &Member) -> Option<Backing> {
        if self.refreshing.contains(&m.address) {
            return None;
        }
        let key = self.held_key(&m.address)?;
        let signed = if same_address(&m.address, &self.address) {
            self.own_list.as_ref()
        } else {
            self.directory.get(&m.address)?.list.as_ref()
        }?;
        let list = signed.open(&key)?;
        (m.identity_key != key || !list.has(&m.device, &m.device_key)).then(|| Backing::Devices {
            address: m.address.clone(),
            list: signed.clone(),
        })
    }

    /// Takes out of room `id`'s group the places [`Self::removals_backed`]
    /// finds, in one commit. None when there are none, or a change of
    /// this device's waits.
    pub(super) fn remove_backed(
        &mut self,
        id: &str,
        key: &hermod_e2ee::RoomKey,
    ) -> Option<Vec<Out>> {
        let dues = self.removals_backed(id);
        if dues.is_empty() {
            return None;
        }
        let backing = CommitBacking {
            dues,
            refresh: false,
        };
        match self.keys.remove(key, &backing) {
            Ok(commit) => commit.map(|c| {
                for r in &backing.dues {
                    self.note_out_why(id, &r.backing);
                }
                Self::commit_carrying(id, c, Vec::new())
            }),
            Err(e) => {
                self.group_failed(id, e);
                None
            }
        }
    }

    /// Remembers a kick of room `id` signed by one of its staff, for as
    /// long as a ticket made before it can last: a device of the
    /// account that comes back with such a ticket is turned down
    /// ([`hermod_proto::due::used_backing`]).
    pub(super) fn remember_kick(
        &mut self,
        id: &str,
        action: &hermod_proto::due::SignedChannelAction,
    ) -> Vec<Out> {
        let Some(a) = action.open(id).filter(|a| a.kind == ActionKind::Kick) else {
            return Vec::new();
        };
        let Some(Target::Channel(name)) = self.rooms.get(id).map(|r| &r.conversation) else {
            return Vec::new();
        };
        if !self.channel_admins(name).iter().any(|s| s.key == action.by) {
            return Vec::new();
        }
        let kept = self.vault.kicks.get(id);
        if kept.is_some_and(|k| k.contains(a)) {
            return Vec::new();
        }
        let (room, action) = (id.to_string(), a.clone());
        self.edit(move |v| {
            let since =
                super::unix_now().saturating_sub(u64::from(hermod_proto::MOST_TICKET_SECONDS));
            let kicks = v.kicks.entry(room.clone()).or_default();
            kicks.retain(|k| k.at >= since);
            if !kicks.contains(&action) {
                kicks.push(action.clone());
            }
            let over = kicks.len().saturating_sub(MOST_KICKS_KEPT);
            kicks.drain(..over);
        })
    }

    /// The newest list of devices of the account at `address` this
    /// device has taken: its own, or one the directory gave.
    pub(super) fn newest_list(&self, address: &str) -> Option<hermod_proto::DeviceList> {
        if same_address(address, &self.address) {
            return self.device_list.clone();
        }
        let listing = self.directory.get(address)?;
        let key = &listing.identity.as_ref()?.identity_key;
        listing.list.as_ref()?.open(key)
    }

    /// The kicks of the account at `address` in room `id` this account
    /// remembers.
    pub(super) fn kicks_of(&self, id: &str, address: &str) -> Vec<ChannelAction> {
        let account = hermod_proto::account_key(address);
        self.vault
            .kicks
            .get(id)
            .map(|k| {
                k.iter()
                    .filter(|a| hermod_proto::account_key(&a.account) == account)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The directory says the account at `address` was closed by its
    /// server: kept if the closure is that server's, by the keys this
    /// device has for it (`keys`, from another server, or this
    /// server's own).
    pub(super) fn closure_listed(
        &mut self,
        address: &str,
        closure: ServerAccountClosure,
        keys: Vec<ServerKey>,
    ) {
        let Some(domain) = split_address(address).1.map(str::to_ascii_lowercase) else {
            return;
        };
        if !same_address(&closure.account, address) {
            return;
        }
        let own = hermod_proto::same_domain(&domain, &self.domain);
        if !own && !keys.is_empty() {
            self.domain_keys.insert(domain.clone(), keys);
        }
        let keys = if own {
            &self.server_keys
        } else {
            match self.domain_keys.get(&domain) {
                Some(keys) => keys,
                None => return,
            }
        };
        if closure.holds(&domain, keys) {
            self.closures
                .insert(hermod_proto::account_key(address), closure);
        }
    }

    /// Sends the leaves this device signed and has not sent: one signed
    /// just before the app stopped goes now.
    pub(super) fn send_unsent_leaves(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        for leave in self.keys.unsent_leaves() {
            let id = leave.room.clone();
            self.left_sent.insert(id.clone());
            out.push(room(RoomRequest::LeaveChannel {
                room: id.clone(),
                leave: Some(leave),
            }));
            self.keys.leave_sent(&id);
        }
        out
    }

    /// Tells the server that this account leaves room `id`'s channel,
    /// with this device's signed leave of its group, if it is in it: a
    /// member's device takes its place out on that.
    pub(super) fn send_leave(&mut self, id: &str) -> Out {
        self.left_sent.insert(id.to_string());
        let leave = self.keys.sign_leave(id);
        if leave.is_some() {
            self.keys.leave_sent(id);
        }
        room(RoomRequest::LeaveChannel {
            room: id.to_string(),
            leave,
        })
    }
}
