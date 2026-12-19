//! Only the outer sequence numbers go into this window. Playback and
//! history keep using the authenticated counter.
use hermod_proto::voice::{PacketWindow, TAIL_WAIT, TalkTail};
use tokio::time::Instant;

use super::{MAX_EARLY, Mic, Session, Source, Speaker};

#[derive(Default)]
pub(super) struct Tail {
    packets: PacketWindow,
    waiting: Option<(u32, Instant)>,
}

impl Tail {
    /// Only the first normal end may start a wait. A cut always wins.
    fn wait(&mut self, hint: TalkTail, now: Instant) -> bool {
        if hint == TalkTail::Cut {
            return false;
        }
        if self.waiting.is_some() {
            return !self.expired(now);
        }
        if let TalkTail::FinalSeq(last) = hint
            && !self.packets.complete(last)
        {
            self.waiting = Some((last, now));
            return true;
        }
        false
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.waiting.map(|(_, at)| at + TAIL_WAIT)
    }

    pub(super) fn expired(&self, now: Instant) -> bool {
        self.deadline().is_some_and(|by| now >= by)
    }

    pub(super) fn duration_ms(&self, started: Instant, now: Instant) -> u32 {
        let end = self.waiting.map_or(now, |(_, at)| at);
        u32::try_from(end.saturating_duration_since(started).as_millis()).unwrap_or(u32::MAX)
    }

    /// Count only packets opened for this turn and this speaker.
    pub(super) fn opened(&mut self, seq: u32) -> bool {
        self.packets.record(seq);
        self.waiting
            .is_some_and(|(last, _)| self.packets.complete(last))
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// Keep stragglers out of the early queue. Stream numbers are
    /// connection-local. A fresh start may reuse a number.
    pub(super) fn forget_audio(&mut self, stream: u32) {
        self.early.retain(|f| f.stream != stream);
        if self.closed_streams.len() == MAX_EARLY {
            self.closed_streams.pop_front();
        }
        self.closed_streams.push_back(stream);
    }

    /// End any pending receive in this room before the next voice or
    /// a local grant. Nothing here can turn on a microphone.
    pub(super) fn finish_tail(&mut self, room: &str) {
        if let Some((&stream, _)) = self.streams.iter().find(|(_, i)| {
            matches!(&i.source, Source::Room(id) if id == room) && i.tail.deadline().is_some()
        }) {
            self.incoming_end(stream, None);
        }
    }

    pub(super) fn room_end(
        &mut self,
        id: &str,
        stream: u32,
        tail: TalkTail,
        reason: Option<String>,
    ) {
        if self.my_stream == Some(stream)
            && matches!(&self.talk_to, Some(Source::Room(room)) if room == id)
        {
            if tail == TalkTail::Cut {
                self.cut_off(reason);
            }
            return;
        }
        let live = self.talks_in.get(id).is_some_and(|(s, _)| *s == stream);
        if live {
            self.talks_in.remove(id);
            self.early_starts.remove(id);
        }
        let Some(incoming) = self.streams.get_mut(&stream) else {
            if live {
                self.forget_audio(stream);
            }
            return;
        };
        if !matches!(&incoming.source, Source::Room(room) if room == id) {
            return;
        }
        if !incoming.ignored && !incoming.held && incoming.tail.wait(tail, Instant::now()) {
            // Scanning and talk-back follow the release, even while
            // the last frames are still in flight.
            self.voice_over(stream);
            return;
        }
        self.finish_incoming(stream, reason, tail == TalkTail::Cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn through(n: u32) -> Tail {
        let mut tail = Tail::default();
        for seq in 0..=n {
            assert!(!tail.opened(seq));
        }
        tail
    }

    #[test]
    fn only_missing_packets_need_time_and_the_wait_is_outside_history() {
        let start = Instant::now();
        let release = start + Duration::from_millis(420);
        let end = TalkTail::FinalSeq(42);
        assert!(!through(42).wait(end, release));
        for ms in [6, 59, 60, 61] {
            let mut tail = through(41);
            assert!(tail.wait(end, release));
            let at = release + Duration::from_millis(ms);
            assert_eq!(tail.expired(at), ms >= 60);
            if !tail.expired(at) {
                assert!(tail.opened(42));
            }
            assert_eq!(tail.duration_ms(start, at), 420);
        }
    }

    #[test]
    fn the_last_packet_does_not_hide_a_gap_or_renew_a_wait() {
        let mut tail = through(40);
        let now = Instant::now();
        assert!(!tail.opened(42));
        assert!(tail.wait(TalkTail::FinalSeq(42), now));
        assert!(!tail.opened(42));
        assert!(tail.wait(
            TalkTail::FinalSeq(u32::MAX),
            now + Duration::from_millis(55)
        ));
        assert_eq!(tail.deadline(), Some(now + TAIL_WAIT));
        assert!(tail.opened(41));
    }

    #[test]
    fn cuts_and_extreme_hints_are_bounded_and_zero_is_a_packet() {
        let now = Instant::now();
        let mut tail = Tail::default();
        assert!(!tail.wait(TalkTail::Empty, now));
        assert!(tail.wait(TalkTail::FinalSeq(0), now));
        assert!(tail.opened(0));
        assert!(!through(0).wait(TalkTail::FinalSeq(0), now));

        let mut missing = through(0);
        assert!(missing.wait(TalkTail::FinalSeq(u32::MAX), now));
        assert!(!missing.opened(u32::MAX));
        assert!(missing.expired(now + TAIL_WAIT));
        assert!(!missing.wait(TalkTail::Cut, now));
    }
}
