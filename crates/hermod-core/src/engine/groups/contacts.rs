//! A pending invitation stays inside the encrypted contact lists.
//! Only a recipient can confirm the pair on a live device binding.
use super::*;
use hermod_proto::contact::{Confirmed, Pair};
use hermod_proto::record::Digest;

#[derive(Default)]
pub(in crate::engine) struct Resolving {
    me: Option<Account>,
    them: Option<Account>,
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(in crate::engine) fn resolve_contact(&mut self, address: &str) -> Vec<Out> {
        self.resolving.insert(address.into(), Resolving::default());
        [self.address.as_str(), address]
            .into_iter()
            .map(|a| {
                send(
                    self.elsewhere(a),
                    None,
                    Request::ContactIdentity { address: a.into() },
                )
            })
            .collect()
    }
    pub(super) fn contact_identity(&mut self, host: &str, account: &Account) -> Vec<Out> {
        if !account.at_home(host) {
            return Vec::new();
        }
        let mut ready = Vec::new();
        for (address, r) in &mut self.resolving {
            if account.address == self.address {
                r.me = Some(account.clone())
            } else if *address == account.address {
                r.them = Some(account.clone())
            } else {
                continue;
            }
            if let (Some(me), Some(them)) = (&r.me, &r.them) {
                ready.push((address.clone(), me.clone(), them.clone()));
            }
        }
        let mut out = Vec::new();
        for (a, me, them) in ready {
            self.resolving.remove(&a);
            out.extend(self.invite_contact(&a, me, them));
        }
        out
    }

    pub(in crate::engine) fn contact_start(&mut self, id: &str) -> Option<Out> {
        if let Target::Contact(name) = &self.rooms.get(id)?.conversation
            && self.contact(name).is_some_and(|c| c.ended)
        {
            self.rooms.get_mut(id)?.closed = true;
            return None;
        }
        let r = self.rooms.get_mut(id)?;
        if r.closed {
            return None;
        }
        r.clean = false;
        let out = match r.group.start(&mut self.keys, &r.key, r.hub.clone()) {
            Ok(out) => out,
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "could not start a contact's group binding");
                return None;
            }
        };
        r.fetching = true;
        self.unanswered.insert(id.into(), std::time::Instant::now());
        self.changes_check = Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
        Some(out)
    }

    fn contact_details(&self, id: &str, b: &Bound) -> Result<(Signed<Pair>, Pair)> {
        let Target::Contact(name) = &self.rooms[id].conversation else {
            anyhow::bail!("not a contact")
        };
        let c = self
            .contact(name)
            .filter(|c| c.added && !c.ended && c.room_key().is_some_and(|k| k.id() == id))
            .context("no contact")?;
        let offer = c.offer.as_ref().context("no signed invitation")?;
        let own = &b.proof.binding.challenge.account;
        let peer = hermod_proto::from_b64(&c.key).context("missing peer key")?;
        let pair = offer
            .open(&own.identity)
            .or_else(|| offer.open(&peer))
            .context("invalid contact invitation")?;
        let other = pair.other(own).context("different contact lifetime")?;
        ensure!(
            pair.valid()
                && pair.room == id
                && pair.channel.host == b.host()
                && other.address == self.contact_address(name)
                && other.identity.as_slice() == peer
                && offer.open(&pair.inviter.identity).as_ref() == Some(&pair),
            "different conversation"
        );
        Ok((offer.clone(), pair))
    }

    pub(super) fn contact_bound(
        &mut self,
        id: &str,
        w: &mut Exchange,
        normal: Vec<Out>,
    ) -> Result<Vec<Out>> {
        let b = w.bound()?;
        let (offer, pair) = self.contact_details(id, b)?;
        let own = &b.proof.binding.challenge.account;
        let recipient = own == &pair.recipient;
        let mut out = Vec::new();
        let request = if recipient {
            let a = self
                .keys
                .secret()
                .and_then(|s| s.accept_contact(&pair, &offer))
                .context("invalid acceptance")?;
            Request::ConfirmContact {
                agreement: Box::new(a),
            }
        } else {
            Request::ContactStatus {
                invitation: offer.digest(),
            }
        };
        if !self.rooms[id].opened {
            if recipient {
                out.push(b.ask(request.clone()));
            } else {
                out.extend(self.open_request(
                    &self.rooms[id].key,
                    b.hub().as_deref(),
                    self.watch_id(id),
                ))
            }
        } else {
            if !w.contact_ok {
                out.push(b.ask(request.clone()))
            }
            out.extend(normal);
        }
        if !w.contact_ok {
            w.contact_request = Some((offer.digest(), request));
            self.changes_check =
                Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
        }
        w.pair = Some(pair);
        Ok(out)
    }

    pub(super) fn confirmed_contact(
        &mut self,
        id: &str,
        w: &mut Exchange,
        answer: &Confirmed,
        keys: &[ServerKey],
    ) -> Result<Vec<Out>> {
        let b = w.bound()?;
        let (offer, pair) = self.contact_details(id, b)?;
        ensure!(
            w.pair.as_ref() == Some(&pair)
                && offer == answer.agreement.invitation
                && keys
                    .iter()
                    .any(|k| answer.verified(&pair, &k.origin(b.host()), now())),
            "invalid contact receipt"
        );
        let mut out = Vec::new();
        if !self.rooms[id].opened {
            out.extend(self.open_request(
                &self.rooms[id].key,
                b.hub().as_deref(),
                self.watch_id(id),
            ));
        } else {
            out.push(b.ask(Request::State { room: id.into() }));
            if w.view.is_some() {
                w.live = None;
            }
        }
        w.contact_ok = true;
        w.contact_request = None;
        Ok(out)
    }
}

impl Exchange {
    pub(in crate::engine) fn contact_poll(&self) -> Option<Out> {
        let (_, ask) = self.contact_request.as_ref()?;
        if self.expiring() {
            return None;
        }
        self.ask(ask.clone()).ok()
    }
    pub(in crate::engine) fn accepted_contact(&self) -> bool {
        self.contact_ok
    }
    pub(in crate::engine) fn opened_contact(&self, id: &str, device: &mut Device) -> Result<Out> {
        if let Some(draft) = device.draft(id)? {
            self.ask(Request::Status {
                attempt: draft.attempt().clone(),
                submission: draft.submission(),
            })
        } else {
            self.ask(Request::State { room: id.into() })
        }
    }
    pub(super) fn confirms(&self, invitation: Digest) -> bool {
        self.contact_request
            .as_ref()
            .is_some_and(|(id, _)| *id == invitation)
    }
}
