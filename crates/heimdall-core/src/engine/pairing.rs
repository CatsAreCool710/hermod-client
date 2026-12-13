//! Pairing tickets, for a server's owners.
//!
//! Two servers put each other on their allow lists with a pairing
//! ticket. An owner makes one here: this device makes the ticket and
//! sends the server its hash, so the server never has the ticket. The
//! owner gives the ticket to the other server's operator, who enters it
//! on that server's command line.

use heimdall_proto::federation::{MOST_PAIR_TICKET_SECONDS, PairingTicket};
use heimdall_proto::{AdminRequest, ClientMessage, JoinTicket};

use super::{Event, Mic, Out, Session, Speaker, account};

/// How many tickets wait for the server's answer at most.
const WAITING: usize = 8;

/// What an owner is told of a new pairing ticket of the server at
/// `domain`, which ends at `expires_at`.
pub fn pair_ticket_words(domain: &str, expires_at: u64) -> String {
    format!(
        "It pairs one server with {domain}, once, and ends {}. Give it to that server's operator in a way you trust. They run heimdall-server federation pair use and enter it.",
        super::passes::ends_words(expires_at)
    )
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Makes a pairing ticket that lasts `minutes`, or as long as the
    /// server gives one, and asks the server to take it.
    pub(super) fn pair_ticket(&mut self, minutes: Option<u32>) -> Vec<Out> {
        let most = MOST_PAIR_TICKET_SECONDS / 60;
        if minutes.is_some_and(|m| m == 0 || m > most) {
            self.say(format!(
                "A pairing ticket lasts from 1 minute to {most} minutes, which is 24 hours."
            ));
            return Vec::new();
        }
        let ticket = JoinTicket::random();
        let hash = ticket.hash().to_vec();
        if self.pair_tickets.len() >= WAITING {
            self.pair_tickets.remove(0);
        }
        self.pair_tickets.push(ticket);
        vec![account(ClientMessage::Admin(AdminRequest::PairTicket {
            hash,
            expires_in: minutes.map(|m| m * 60),
        }))]
    }

    /// The server took a pairing ticket by its hash: if this device
    /// made it, it is shown, this once.
    pub(super) fn pair_ticket_created(&mut self, hash: &[u8], expires_at: u64) {
        let Some(at) = self
            .pair_tickets
            .iter()
            .position(|ticket| ticket.hash().as_slice() == hash)
        else {
            return;
        };
        let ticket = PairingTicket {
            domain: self.domain.to_string(),
            ticket: self.pair_tickets.remove(at),
        };
        self.emit(Event::PairTicket {
            ticket: ticket.to_string(),
            about: pair_ticket_words(&ticket.domain, expires_at),
        });
    }
}
