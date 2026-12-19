//! A due for rules, refresh or history never authorizes a removal.
//! A signed departure is durable until its original host acknowledges
//! the exact device signature. Only the host proposes a Remove.
use super::{Mic, Out, Session, Speaker, Target, groups, room};
use hermod_proto::due::{ActionKind, ChannelAction, Due, DueRefusal};
use hermod_proto::{RoomRequest, same_address, wire::Request};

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

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(super) fn due_arrived(&mut self, id: &str, n: u64, carry: bool, due: Due) -> Vec<Out> {
        let Some(r) = self.rooms.get(id).filter(|r| r.opened && !r.closed) else {
            return Vec::new();
        };
        match due {
            Due::History { .. } if carry => self.hand_history(id, n, due),
            Due::History { .. } => Vec::new(),
            Due::Rules => self.open_room(id).into_iter().collect(),
            Due::Refresh if carry => {
                let key = r.key.clone();
                if self.renewed.get(id).is_none_or(|last| {
                    super::unix_now().saturating_sub(*last)
                        >= hermod_proto::due::REFRESH_FLOOR_SECONDS
                }) {
                    let submitted = self.renew_group(id, &key);
                    if !submitted.is_empty() {
                        return submitted;
                    }
                }
                vec![room(RoomRequest::DueRefused {
                    room: id.into(),
                    id: n,
                    reason: DueRefusal::NotYet,
                })]
            }
            Due::Refresh => Vec::new(),
        }
    }

    pub(super) fn note_out_why(&mut self, id: &str, address: &str, why: OutWhy) {
        if self.out_why.len() >= MOST_OUT_WHY {
            self.out_why.clear()
        }
        self.out_why
            .insert((id.to_string(), hermod_proto::account_key(address)), why);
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

    /// Retry independently of the current channel list. A dropped link
    /// cannot acknowledge a departure or redirect it to another host.
    pub(super) fn send_unsent_leaves(&mut self) -> Vec<Out> {
        let Ok(queue) = self.keys.departures() else {
            self.say("Could not read pending departures. They are still saved on this device.");
            return Vec::new();
        };
        let key = self.keys.device_key();
        queue
            .into_iter()
            .filter_map(|pending| {
                let place = pending.signed.open(&key)?.place;
                let hub = (pending.host != self.domain).then_some(pending.host);
                Some(groups::send(
                    hub,
                    None,
                    Request::Leave {
                        place: Box::new(place),
                        departure: pending.signed,
                    },
                ))
            })
            .collect()
    }

    pub(super) fn send_leave(&mut self, id: &str) -> Vec<Out> {
        self.left_sent.insert(id.into());
        let mut out = Vec::new();
        match self.keys.checkpoint(id) {
            Ok(Some(pin)) => {
                let place = pin.own();
                let host = &pin.base().channel.host;
                match self.keys.queue_departure(place) {
                    Ok(departure) => out.push(groups::send(
                        (host != &self.domain).then(|| host.clone()),
                        None,
                        Request::Leave {
                            place: Box::new(place.clone()),
                            departure,
                        },
                    )),
                    Err(e) => {
                        tracing::warn!(error = %format!("{e:#}"), "could not save a departure");
                        self.say("Could not save the departure. This device will keep the channel closed.");
                        return out;
                    }
                }
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "no confirmed membership to leave from");
                self.say("Waiting for a confirmed membership before leaving.");
                return out;
            }
        }
        out.push(room(RoomRequest::LeaveChannel { room: id.into() }));
        out
    }
}
