//! Keys pinned for the members of conversations who are not contacts.
//!
//! The directory says what an account's identity key is, and the server
//! answers the directory. A device that trusted the directory as it
//! answers now could be told, at any time, that a member of a channel has
//! a new key, and take the server's own device for theirs. So the
//! identity key of every account seen in a channel's encrypted group is
//! pinned in the saved lists, as contacts' keys are, with the newest
//! version of their device list: every device of the account shares the
//! pins, and a restart forgets none of them.
//!
//! A pinned key that changes is said in every channel where the account
//! is. Before this account next talks in an invite-only channel where a
//! member's keys changed, it is warned, as for a newcomer. A member
//! verified by safety words, from **Who can hear**, has their audio held
//! until the new keys are accepted, as a verified contact has.
//!
//! The pins are bounded: the newest [`MAX_MEMBER_PINS`] accounts, the
//! one used longest ago going first. A key is kept as a hash, which is
//! all a comparison needs, so that the saved lists stay small.
//!
//! This does not stop the first sight of a false key (trust on first
//! use); comparing safety words does.

use std::collections::{BTreeSet, HashMap};

use hermod_proto::Target;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use super::{Event, Mic, Out, Session, Speaker, Tone, Vault, unix_now};

/// The most accounts whose keys are pinned besides contacts.
pub(super) const MAX_MEMBER_PINS: usize = 4096;

/// How many days a pin's last use may lag before it is brought up to
/// date: often enough to order the pins by use, rarely enough not to
/// save the lists at every lookup.
const USED_EVERY_DAYS: u32 = 7;

/// A member's pinned keys, in the saved lists ([`Vault`]). Short field
/// names: there may be thousands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct MemberPin {
    /// The hash of the identity key trusted for them ([`key_hash`]): the
    /// first seen, or one taken since.
    #[serde(rename = "k")]
    pub(super) key: String,
    /// Verified by safety words.
    #[serde(rename = "v", default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) verified: bool,
    /// The hash of a new key seen while verified, waiting to be accepted.
    #[serde(rename = "n", default, skip_serializing_if = "Option::is_none")]
    pub(super) new_key: Option<String>,
    /// The newest version of their device list signed by the trusted key.
    #[serde(rename = "l", default, skip_serializing_if = "is_zero")]
    pub(super) list: u64,
    /// The day (since 1970) the pin was last used.
    #[serde(rename = "u", default)]
    pub(super) used: u32,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// What is pinned of an identity key: the first 16 bytes of its SHA-256,
/// base64.
pub(super) fn key_hash(key: &[u8]) -> String {
    hermod_proto::to_b64(&sha2::Sha256::digest(key)[..16])
}

/// Today, in days since 1970.
fn today() -> u32 {
    (unix_now() / 86_400) as u32
}

impl MemberPin {
    /// A key first seen today.
    fn first(key: String, used: u32) -> Self {
        Self {
            key,
            verified: false,
            new_key: None,
            list: 0,
            used,
        }
    }
}

impl Vault {
    /// Pins `key` for `address`, or brings the pin's last use up to
    /// date, keeping the newest [`MAX_MEMBER_PINS`].
    fn pin_member(&mut self, address: &str, pin: MemberPin) {
        self.members.insert(address.to_string(), pin);
        while self.members.len() > MAX_MEMBER_PINS {
            let oldest = self
                .members
                .iter()
                .filter(|(a, _)| *a != address)
                .min_by_key(|(a, p)| (p.used, (*a).clone()))
                .map(|(a, _)| a.clone());
            match oldest {
                Some(a) => self.members.remove(&a),
                None => break,
            };
        }
    }
}

/// What to do about a member's key, from the pin and the key the
/// directory gives now.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    /// The pinned key, or the new key already waiting; nothing to say.
    Same,
    /// First seen: pinned now.
    First,
    /// Another key than the one pinned.
    Changed { verified: bool },
}

fn compare(pin: Option<&MemberPin>, hash: &str) -> Seen {
    match pin {
        None => Seen::First,
        Some(p) if p.key == hash || p.new_key.as_deref() == Some(hash) => Seen::Same,
        Some(p) => Seen::Changed {
            verified: p.verified,
        },
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// The channels whose encrypted group has a device of `address`, by
    /// room id, with their names.
    fn channels_with(&mut self, address: &str) -> Vec<(String, String)> {
        let channels: Vec<(String, String)> = self
            .rooms
            .iter()
            .filter_map(|(id, r)| match &r.conversation {
                Target::Channel(name) => Some((id.clone(), name.clone())),
                Target::Contact(_) => None,
            })
            .collect();
        let mut found: Vec<(String, String)> = channels
            .into_iter()
            .filter(|(id, _)| self.keys.members(id).iter().any(|m| m.address == address))
            .collect();
        found.sort_by(|a, b| a.1.cmp(&b.1));
        found
    }

    /// A pinned member, by name or address: their address and pin. A
    /// contact is not one: contacts keep their own pins.
    pub(super) fn member_pin(&self, name: &str) -> Option<(String, MemberPin)> {
        if self.contact(name).is_some() {
            return None;
        }
        let address = self.contact_address(name);
        self.vault
            .members
            .get(&address)
            .map(|p| (address.clone(), p.clone()))
    }

    /// The directory gave `key` for `address`, who is not a contact:
    /// pins it if `address` is in a channel here, and says so if it is
    /// not the key pinned. Before the device list is looked at, so that
    /// a list under a new key is judged by that key.
    pub(super) fn check_member_keys(&mut self, address: &str, key: &[u8]) -> Vec<Out> {
        if address == self.address || self.contact(address).is_some() {
            return Vec::new();
        }
        let hash = key_hash(key);
        let pin = self.vault.members.get(address).cloned();
        let channels = self.channels_with(address);
        let day = today();
        match compare(pin.as_ref(), &hash) {
            Seen::Same => {
                let pin = pin.expect("compared with a pin");
                if pin.used.saturating_add(USED_EVERY_DAYS) > day {
                    return Vec::new();
                }
                let address = address.to_string();
                self.edit(move |v| {
                    if let Some(p) = v.members.get_mut(&address) {
                        p.used = p.used.max(day);
                    }
                })
            }
            Seen::First if channels.is_empty() => Vec::new(),
            Seen::First => {
                let address = address.to_string();
                self.edit(move |v| {
                    if !v.members.contains_key(&address) {
                        v.pin_member(&address, MemberPin::first(hash.clone(), day));
                    }
                })
            }
            Seen::Changed { verified } => {
                tracing::warn!(%address, verified, "a channel member's keys changed");
                self.member_keys_changed(address, &channels, verified);
                let address = address.to_string();
                self.edit(move |v| {
                    if let Some(p) = v.members.get_mut(&address) {
                        if p.verified {
                            p.new_key = Some(hash.clone());
                        } else {
                            p.key = hash.clone();
                            p.new_key = None;
                            p.list = 0;
                        }
                        p.used = p.used.max(day);
                    }
                })
            }
        }
    }

    /// Says in each channel where `address` is that their keys changed,
    /// and notes it for the warning before talking in an invite-only one.
    fn member_keys_changed(
        &mut self,
        address: &str,
        channels: &[(String, String)],
        verified: bool,
    ) {
        let who = self.display(address);
        if !channels.is_empty() {
            self.speaker.tone(Tone::KeysChanged);
        }
        for (id, channel) in channels {
            self.say(if verified {
                format!(
                    "Warning: {who}'s keys changed in {channel} since you verified them. Their audio is held until you accept the new keys. Compare safety words with {who} first, in person or by phone."
                )
            } else {
                format!(
                    "{who}'s keys changed in {channel}, perhaps because they set up the app again. Compare safety words with them if you want to be sure."
                )
            });
            if self.is_private(channel) {
                self.keys_changed_in
                    .entry(id.clone())
                    .or_default()
                    .insert(address.to_string());
                self.people_changed = true;
            }
            self.emit(Event::KeysChanged {
                contact: self.full_address(address),
                verified,
                channel: Some(channel.clone()),
            });
        }
    }

    /// The newest version of `address`'s device list seen under `key`, if
    /// it is the key pinned for them: a list under another key starts
    /// its own count.
    pub(super) fn member_list_seen(&self, address: &str, key: &[u8]) -> u64 {
        self.vault
            .members
            .get(address)
            .filter(|p| p.key == key_hash(key))
            .map_or(0, |p| p.list)
    }

    /// Remembers that `address`'s device list under `key` is at `version`,
    /// if `key` is the one pinned for them.
    pub(super) fn remember_member_list(
        &mut self,
        address: &str,
        key: &[u8],
        version: u64,
    ) -> Vec<Out> {
        if self.member_list_seen(address, key) >= version
            || !self.vault.members.contains_key(address)
        {
            return Vec::new();
        }
        let (address, hash) = (address.to_string(), key_hash(key));
        self.edit(move |v| {
            if let Some(p) = v.members.get_mut(&address)
                && p.key == hash
            {
                p.list = p.list.max(version);
            }
        })
    }

    /// The members of invite-only room `id` whose keys changed since this
    /// account last spoke there, by address. With `go_ahead`, the next
    /// turn goes on past them.
    pub(super) fn changed_since_spoke(&mut self, id: &str, go_ahead: bool) -> Vec<String> {
        let now: BTreeSet<String> = self.listeners(id).into_iter().map(|l| l.address).collect();
        let changed: Vec<String> = self
            .keys_changed_in
            .get(id)
            .map(|c| c.intersection(&now).cloned().collect())
            .unwrap_or_default();
        if go_ahead && self.keys_changed_in.remove(id).is_some() {
            self.people_changed = true;
        }
        changed
    }

    /// Shows the safety words to compare with a member who is not a
    /// contact, for the key the directory gives now: a new key waiting
    /// is the one to check.
    pub(super) fn member_safety_words(&mut self, name: &str) -> Vec<Out> {
        let address = self.contact_address(name);
        let theirs = self
            .directory
            .get(&address)
            .and_then(|l| l.identity.as_ref())
            .map(|i| i.identity_key.clone());
        let (Some(mine), Some(theirs)) = (
            self.identity.as_ref().map(|i| i.identity_key.clone()),
            theirs,
        ) else {
            let who = self.display(&address);
            self.say(format!(
                "{who}'s keys are not known here yet. Try again once they are in one of your channels."
            ));
            return Vec::new();
        };
        // Pinned now if they were not, so that verifying them holds.
        let hash = key_hash(&theirs);
        let day = today();
        let pinned = address.clone();
        let out = self.edit(move |v| {
            if !v.members.contains_key(&pinned) {
                v.pin_member(&pinned, MemberPin::first(hash.clone(), day));
            }
        });
        let words = hermod_e2ee::safety_words(&self.address, &mine, &address, &theirs);
        let rows = words
            .into_iter()
            .map(|row| super::SafetyRow {
                own: row.address == self.address,
                address: row.address,
                words: row.words.into_iter().map(str::to_string).collect(),
            })
            .collect();
        self.emit(Event::SafetyWords {
            contact: self.full_address(&address),
            member: true,
            words: rows,
        });
        out
    }

    /// Takes a pinned member's new keys.
    pub(super) fn accept_member_keys(&mut self, address: String) -> Vec<Out> {
        let who = self.display(&address);
        self.say(format!(
            "Accepted {who}'s new keys. They are no longer marked verified; compare safety words again to verify them."
        ));
        let mut out = self.edit(move |v| {
            if let Some(p) = v.members.get_mut(&address)
                && let Some(new) = p.new_key.take()
            {
                p.key = new;
                p.verified = false;
                p.list = 0;
            }
        });
        out.extend(self.tidy_all());
        out
    }

    /// Marks a pinned member verified, or not.
    pub(super) fn verify_member(&mut self, address: String, verified: bool) -> Vec<Out> {
        let who = self.display(&address);
        self.say(if verified {
            format!("Marked {who} as verified.")
        } else {
            format!("{who} is no longer marked verified.")
        });
        let mut out = self.edit(move |v| {
            if let Some(p) = v.members.get_mut(&address) {
                p.verified = verified;
            }
        });
        out.extend(self.tidy_all());
        out
    }

    /// The pins of verified members, by address, for [`super::Policy`]:
    /// a device under another key is not heard until it is accepted.
    pub(super) fn verified_member_pins(&self) -> HashMap<String, String> {
        self.vault
            .members
            .iter()
            .filter(|(_, p)| p.verified)
            .map(|(a, p)| (a.clone(), p.key.clone()))
            .collect()
    }

    /// A verified member in room `id` with a device under other keys than
    /// the ones verified, by address: nothing is sent there until the
    /// new keys are accepted.
    pub(super) fn held_in(&mut self, id: &str) -> Option<String> {
        self.keys
            .members(id)
            .into_iter()
            .find(|m| {
                m.address != self.address
                    && self
                        .vault
                        .members
                        .get(&m.address)
                        .is_some_and(|p| p.verified && p.key != key_hash(&m.identity_key))
            })
            .map(|m| m.address)
    }

    /// Whether `address` is a verified member, with the keys verified.
    pub(super) fn member_verified(&self, address: &str) -> bool {
        self.vault
            .members
            .get(address)
            .is_some_and(|p| p.verified && p.new_key.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(key: &str, used: u32) -> MemberPin {
        MemberPin::first(key.into(), used)
    }

    /// A key is the one pinned, or the new one waiting; anything else is
    /// a change, said with whether they were verified.
    #[test]
    fn a_key_other_than_the_pinned_one_is_a_change() {
        assert_eq!(compare(None, "a"), Seen::First);
        assert_eq!(compare(Some(&pin("a", 1)), "a"), Seen::Same);
        assert_eq!(
            compare(Some(&pin("a", 1)), "b"),
            Seen::Changed { verified: false }
        );
        let held = MemberPin {
            verified: true,
            new_key: Some("b".into()),
            ..pin("a", 1)
        };
        assert_eq!(compare(Some(&held), "b"), Seen::Same);
        assert_eq!(compare(Some(&held), "c"), Seen::Changed { verified: true });
    }

    /// Past the bound, the pin used longest ago goes, never the one being
    /// pinned.
    #[test]
    fn the_pin_used_longest_ago_goes_first() {
        let mut v = Vault::default();
        for i in 0..MAX_MEMBER_PINS {
            v.pin_member(&format!("p{i}@example.org"), pin("k", 100 + i as u32));
        }
        v.pin_member("p0@example.org", pin("k", 5000));
        v.pin_member("new@example.org", pin("k", 1));
        assert_eq!(v.members.len(), MAX_MEMBER_PINS);
        assert!(v.members.contains_key("new@example.org"));
        assert!(v.members.contains_key("p0@example.org"));
        assert!(!v.members.contains_key("p1@example.org"));
    }

    /// A pin is small in the saved lists: short names, nothing default.
    #[test]
    fn a_pin_is_small() {
        let json = serde_json::to_string(&pin(&key_hash(&[7; 32]), 20_000)).unwrap();
        assert_eq!(
            json.len(),
            r#"{"k":"0123456789012345678901","u":20000}"#.len()
        );
    }
}
