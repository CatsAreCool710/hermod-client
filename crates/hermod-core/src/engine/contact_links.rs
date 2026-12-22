//! Contact links, and the contact tickets in them.
//!
//! An account chooses whose contact requests reach it. A contact link
//! lets its holder past that choice: it holds a ticket this device
//! made, of which the account's server keeps only the hash. Whoever
//! follows the link puts the ticket in their contact request, inside
//! the sealed note. When such a request arrives that the account's
//! choice would drop, this device asks its own server whether the
//! ticket holds, and shows the request if it does. A ticket gets nobody
//! past a block.

use hermod_e2ee::Invite;
use hermod_proto::{
    ClientMessage, ContactLink, ContactTicketAnswer, ContactTicketRequest, JoinTicket, RoomRequest,
    TicketInfo,
};

use super::links::{LinkTerms, link_rest, span_words};
use super::{Command, Event, Mic, Out, Session, Speaker, account, one_line, room};

/// What is done with the account's contact links
/// ([`Command::ContactLink`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ContactLinkAct {
    /// Make one, to share: [`Event::ContactLink`].
    Create(LinkTerms),
    /// The open ones: [`Event::ContactLinks`].
    List,
    /// Revoke the one with this number.
    Revoke(u64),
    RevokeAll,
}

/// The terms a contact link has unless others are chosen: 7 days, 1
/// person, no label.
pub fn contact_link_terms() -> LinkTerms {
    LinkTerms {
        expires_in: Some(7 * 86_400),
        uses: Some(1),
        label: None,
        guest: None,
        listener: false,
    }
}

/// What a new contact link is told with: "It lasts 7 days and lets 1
/// person send you a contact request, whatever requests you take
/// otherwise."
pub fn contact_link_words(terms: &LinkTerms) -> String {
    let lasts = match terms.expires_in {
        Some(seconds) => format!("lasts {}", span_words(seconds.into())),
        None => "does not end".to_string(),
    };
    let lets = match terms.uses {
        Some(1) => "1 person".to_string(),
        Some(n) => format!("{n} people"),
        None => "any number of people".to_string(),
    };
    format!(
        "It {lasts} and lets {lets} send you a contact request, whatever requests you take otherwise."
    )
}

/// The lines of the account's open contact links, at time `now`: "You
/// have 1 open contact link:", then "Link 12: label Choir, ends in 6
/// days, 1 use left, not used yet."
pub fn contact_link_lines(links: &[TicketInfo], now: u64) -> Vec<String> {
    let head = match links.len() {
        0 => return vec!["You have no open contact links.".to_string()],
        1 => "You have 1 open contact link:".to_string(),
        n => format!("You have {n} open contact links:"),
    };
    std::iter::once(head)
        .chain(links.iter().map(|link| {
            format!(
                "Link {}:{}",
                link.id,
                link_rest(link, now).trim_start_matches(',')
            )
        }))
        .collect()
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    pub(super) fn contact_link(&mut self, act: ContactLinkAct) -> Vec<Out> {
        let ask = |request| vec![account(ClientMessage::ContactTickets { request })];
        match act {
            ContactLinkAct::Create(terms) => {
                // A contact link has a channel link's limits: one check.
                let label = match terms.ticket_terms() {
                    Ok(checked) => checked.label,
                    Err(why @ hermod_proto::BadTicketTerms::Label) => {
                        self.say(why.to_string());
                        return Vec::new();
                    }
                    Err(_) => {
                        self.say("A contact link lasts at most a year and lets at most 100,000 people send a request.");
                        return Vec::new();
                    }
                };
                // The link names the account as addresses are compared.
                let (name, domain) = hermod_proto::split_address(&self.address);
                let own = hermod_proto::address_key(name, domain.unwrap_or(&self.domain));
                let (name, domain) = hermod_proto::split_address(&own);
                let ticket = JoinTicket::random();
                let hash = ticket.hash().to_vec();
                let link = ContactLink {
                    domain: domain.unwrap_or_default().to_string(),
                    name: name.to_string(),
                    ticket,
                };
                let terms = LinkTerms { label, ..terms };
                let request = ContactTicketRequest::Create {
                    hash: hash.clone(),
                    label: terms.label.clone(),
                    expires_in: terms.expires_in,
                    uses: terms.uses,
                };
                // Kept only until the server has the hash.
                self.pending_contact_links
                    .insert(hash, (link.share(self.web.share.as_deref()), terms));
                ask(request)
            }
            ContactLinkAct::List => ask(ContactTicketRequest::List),
            ContactLinkAct::Revoke(id) => ask(ContactTicketRequest::Revoke { id: Some(id) }),
            ContactLinkAct::RevokeAll => ask(ContactTicketRequest::Revoke { id: None }),
        }
    }

    /// The server answered about this account's contact tickets.
    pub(super) fn contact_tickets_answered(&mut self, answer: ContactTicketAnswer) -> Vec<Out> {
        match answer {
            ContactTicketAnswer::Created { hash, .. } => {
                let Some((link, terms)) = self.pending_contact_links.remove(&hash) else {
                    return Vec::new();
                };
                let mut about = contact_link_words(&terms);
                if self.is_local_account() {
                    about.push_str(&format!(
                        " Your account is local to {0}, so the link works only for people on {0}.",
                        self.domain
                    ));
                }
                self.emit(Event::ContactLink { link, about });
                Vec::new()
            }
            ContactTicketAnswer::List { tickets } => {
                let links: Vec<TicketInfo> = tickets
                    .into_iter()
                    .take(hermod_proto::MOST_CONTACT_TICKETS as usize)
                    .map(|link| TicketInfo {
                        by: one_line(&link.by, 320),
                        label: link
                            .label
                            .map(|l| one_line(&l, hermod_proto::MAX_TICKET_LABEL))
                            .filter(|l| !l.is_empty()),
                        ..link
                    })
                    .collect();
                let lines = contact_link_lines(&links, super::unix_now());
                self.emit(Event::ContactLinks { links, lines });
                Vec::new()
            }
            ContactTicketAnswer::Revoked { count } => {
                self.say(match count {
                    0 => "No open contact link was revoked.".to_string(),
                    1 => "Revoked 1 contact link. Nobody new can send you a contact request with it. Your contacts stay.".to_string(),
                    n => format!(
                        "Revoked {n} contact links. Nobody new can send you a contact request with them. Your contacts stay."
                    ),
                });
                Vec::new()
            }
            ContactTicketAnswer::Checked { from, refused } => {
                let from = self.contact_address(&from);
                let (held, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.ticket_waits)
                    .into_iter()
                    .partition(|(_, invite)| self.contact_address(&invite.from) == from);
                self.ticket_waits = rest;
                let mut out = Vec::new();
                for (item, invite) in held {
                    if refused.is_none() && !self.directory.contains_key(&from) {
                        // The ticket holds, and its sender was not
                        // looked up before that was known. They are
                        // now, and the request is taken when the
                        // answer comes.
                        self.ticket_passed.insert(from.clone());
                        out.extend(self.lookup(&invite.from, true));
                        self.invites.push((item, invite));
                    } else if refused.is_none() {
                        self.ticket_passed.insert(from.clone());
                        out.extend(self.invitation(item, invite));
                        self.ticket_passed.remove(&from);
                    } else {
                        // Dropped as it would have been, and its sender
                        // is not told.
                        tracing::debug!("a contact request whose ticket does not hold");
                        out.push(account(ClientMessage::InboxAck { id: item }));
                    }
                }
                out
            }
        }
    }

    /// A contact request this account's choice would drop came with a
    /// ticket: asks the account's server whether it holds, and keeps
    /// the request until it answers. `None` when there is no ticket to
    /// ask about.
    pub(super) fn ask_contact_ticket(
        &mut self,
        item: i64,
        address: &str,
        invite: &Invite,
    ) -> Option<Vec<Out>> {
        let ticket = invite.ticket.clone()?;
        if invite.channel.is_some() || self.is_blocked(address) {
            return None;
        }
        if !self.ticket_waits.iter().any(|(id, _)| *id == item) {
            self.ticket_waits.push((item, invite.clone()));
        }
        Some(vec![account(ClientMessage::ContactTickets {
            request: ContactTicketRequest::Use {
                ticket,
                from: address.to_string(),
            },
        })])
    }

    /// Follows the contact link in `text`, or says why it is none.
    pub(super) fn follow_contact_link(&mut self, text: &str, ask: bool) -> Vec<Out> {
        match text.parse::<ContactLink>() {
            Ok(link) => self.add_contact_link(link, ask),
            Err(e) => {
                self.say(e);
                Vec::new()
            }
        }
    }

    /// Follows a contact link: sends the account it is for a contact
    /// request that carries the link's ticket. With `ask`, says whom the
    /// link is for and asks first.
    fn add_contact_link(&mut self, link: ContactLink, ask: bool) -> Vec<Out> {
        let address = self.contact_address(&link.address());
        if address == self.address {
            self.say("That is your own contact link.");
            return Vec::new();
        }
        let shown = super::printable(&self.full_address(&address));
        if ask {
            self.emit(Event::Confirm {
                question: format!(
                    "This is a contact link for {shown}. Send them a contact request?"
                ),
                command: Box::new(Command::AddContactLink(link.to_string())),
            });
            return Vec::new();
        }
        // A request sent before that they did not take, or have not
        // answered: this one, with the ticket, replaces it.
        let mut out = Vec::new();
        if let Some(c) = self.contact(&address).cloned()
            && c.added
            && !self.mutual(&c)
        {
            if let Some(old) = c.room_key().map(|k| k.id()) {
                out.push(room(RoomRequest::Close { room: old }));
            }
            let name = c.name.clone();
            out.extend(self.edit(move |v| {
                v.contacts
                    .retain(|c| !hermod_proto::same_address(&c.name, &name));
            }));
        }
        self.contact_link_tickets
            .insert(address.clone(), link.ticket);
        out.extend(self.add_contact(&address));
        // Nothing is being looked up: they are a contact already, or
        // the address is no good. The ticket is not kept.
        if !self.adding.contains(&address) {
            self.contact_link_tickets.remove(&address);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_links_are_said_with_their_terms() {
        assert_eq!(
            contact_link_words(&contact_link_terms()),
            "It lasts 7 days and lets 1 person send you a contact request, whatever requests you take otherwise."
        );
        assert_eq!(
            contact_link_words(&LinkTerms {
                expires_in: None,
                uses: None,
                label: None,
                guest: None,
                listener: false,
            }),
            "It does not end and lets any number of people send you a contact request, whatever requests you take otherwise."
        );
        assert_eq!(
            contact_link_lines(&[], 0),
            ["You have no open contact links."]
        );
        let link = TicketInfo {
            id: 12,
            by: "kim@example.org".into(),
            label: Some("Choir".into()),
            created_at: 0,
            expires_at: Some(6 * 86_400),
            uses_left: Some(1),
            used: 0,
            guest: None,
            listener: false,
        };
        assert_eq!(
            contact_link_lines(std::slice::from_ref(&link), 0),
            [
                "You have 1 open contact link:",
                "Link 12: label Choir, ends in 6 days, 1 use left, not used yet."
            ]
        );
        let plain = TicketInfo {
            id: 13,
            label: None,
            expires_at: None,
            uses_left: None,
            used: 2,
            ..link.clone()
        };
        assert_eq!(
            contact_link_lines(&[link, plain], 0)[2],
            "Link 13: does not end, any number of uses, used 2 times."
        );
    }
}
