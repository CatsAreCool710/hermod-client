//! What the selected conversation will send with a given pair of
//! preferences. Keep this calculation shared with the live microphone.
use super::{Event, Mic, Session, Speaker};
use crate::audio::{PacketLength, Quality};
use crate::audio_settings::{PacketsChoice, QualityChoice};
use hermod_proto::moderation::QualityRange;
use hermod_proto::{Target, VoiceLimits};
use serde::{Deserialize, Serialize};

/// Only settings and limits, with no account or conversation identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceInput {
    highest: Quality,
    shortest: PacketLength,
    channel: Option<QualityRange>,
    adapted: Option<(QualityChoice, Option<PacketLength>, usize)>,
}

fn step(
    quality: QualityChoice,
    packets: PacketsChoice,
    adapted: Option<(QualityChoice, Option<PacketLength>, usize)>,
) -> (Quality, PacketLength) {
    let steps = crate::adapt::ladder(quality, packets);
    let at = match adapted {
        Some((q, p, level)) if (q, p) == (quality, packets.fixed()) => level,
        _ => 0,
    };
    steps[at.min(steps.len() - 1)]
}

fn name(q: Quality) -> &'static str {
    match q {
        Quality::Minimal => "Minimal",
        Quality::UltraLow => "Ultra low",
        Quality::VeryLow => "Very low",
        Quality::Low => "Low",
        Quality::Medium => "Medium",
        Quality::Standard => "Standard",
        Quality::High => "High",
        Quality::Uhq => "UHQ",
    }
}

impl VoiceInput {
    fn apply(self, (quality, packets): (Quality, PacketLength)) -> (Quality, PacketLength) {
        let channel = self.channel.map_or(quality, |range| range.keep(quality));
        (channel.min(self.highest), packets.max(self.shortest))
    }

    /// Preview an edit without applying it or changing a saved preference.
    pub fn describe(self, quality: QualityChoice, packets: PacketsChoice) -> String {
        let wanted = step(quality, packets, self.adapted);
        let (actual, length) = self.apply(wanted);
        let ms = actual.packet_ms(length);
        let mut text = format!(
            "Sends at {} here in {ms} ms packets. The server allows up to {}.",
            name(actual),
            name(self.highest)
        );
        if let Some(range) = self.channel {
            let rule = if range.lowest > self.highest {
                format!(
                    "The server limit takes priority over this channel's minimum of {}.",
                    name(range.lowest)
                )
            } else if range.lowest == range.highest {
                format!("This channel requires {}.", name(range.lowest))
            } else if wanted.0 < range.lowest {
                format!("This channel requires at least {}.", name(range.lowest))
            } else {
                format!(
                    "This channel allows {} through {}.",
                    name(range.lowest),
                    name(range.highest)
                )
            };
            text.push(' ');
            text.push_str(&rule);
        }
        if self.shortest > PacketLength::Ms10 {
            text.push_str(&format!(
                " The server's packet setting is {} ms.",
                self.shortest.ms()
            ));
        }
        if ms < length.ms() {
            text.push_str(&format!(
                " {} uses packets no longer than {ms} ms.",
                name(actual)
            ));
        }
        text
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    fn adapted_voice(&self) -> Option<(QualityChoice, Option<PacketLength>, usize)> {
        let level = self.adapt.level();
        (level != 0).then_some((self.adapt_for.0, self.adapt_for.1.fixed(), level))
    }

    pub(super) fn auto_step(&self) -> (Quality, PacketLength) {
        let settings = crate::audio_settings::get();
        step(settings.quality, settings.packet_ms, self.adapted_voice())
    }

    fn input_for(&self, to: Option<&Target>) -> Option<VoiceInput> {
        let home = self.home_voice?;
        let room = to
            .and_then(|target| self.room_of(target))
            .and_then(|id| self.rooms.get(&id))
            .filter(|r| r.opened);
        Some(VoiceInput {
            highest: room.map_or(home.voice_quality, |r| r.quality),
            shortest: room.map_or(home.voice_packet_ms, |r| r.packet_ms),
            channel: room.and_then(|r| r.channel.as_ref()?.rules.as_ref()?.quality),
            adapted: self.adapted_voice(),
        })
    }

    pub(super) fn voice_at(&self, to: &Target) -> (Quality, PacketLength) {
        let wanted = self.auto_step();
        self.input_for(Some(to))
            .map_or(wanted, |input| input.apply(wanted))
    }

    pub(super) fn home_limits(&mut self, limits: VoiceLimits) {
        if self.home_voice.map(|v| v.talk_seconds) != Some(limits.talk_seconds) {
            self.emit(Event::ServerTalkLimit(limits.talk_seconds));
        }
        self.home_voice = Some(limits);
        self.refresh_voice_input();
    }

    pub(super) fn refresh_voice_input(&mut self) {
        if let Some(input) = self.input_for(self.selected.as_ref())
            && self.shown_voice != Some(input)
        {
            self.shown_voice = Some(input);
            self.emit(Event::VoiceInput(input));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_preference_follows_each_host_and_the_channels_range() {
        let high = VoiceInput {
            highest: Quality::High,
            shortest: PacketLength::Ms20,
            channel: None,
            adapted: None,
        };
        let packets = PacketsChoice::Fixed(PacketLength::Ms10);
        let preview = |here: VoiceInput| here.describe(QualityChoice::Uhq, packets);
        assert_eq!(
            preview(high),
            "Sends at High here in 20 ms packets. The server allows up to High. The server's packet setting is 20 ms."
        );
        let remote = VoiceInput {
            highest: Quality::Uhq,
            shortest: PacketLength::Ms10,
            ..high
        };
        assert_eq!(
            preview(remote),
            "Sends at UHQ here in 10 ms packets. The server allows up to UHQ."
        );
        let channel = VoiceInput {
            channel: Some(QualityRange {
                lowest: Quality::Medium,
                highest: Quality::Standard,
            }),
            ..remote
        };
        assert!(preview(channel).contains("Sends at Standard here"));
        let raised = channel.describe(QualityChoice::Low, packets);
        assert!(raised.contains("Sends at Medium here in 40 ms packets"));
        assert!(raised.contains("requires at least Medium"));
        assert!(preview(high).contains("Sends at High here"));
        let reduced = VoiceInput {
            highest: Quality::Low,
            ..channel
        };
        let text = preview(reduced);
        assert!(text.starts_with("Sends at Low here"));
        assert!(text.contains("takes priority"));
        let longer = remote.describe(QualityChoice::Uhq, PacketsChoice::Fixed(PacketLength::Ms40));
        assert!(longer.starts_with("Sends at UHQ here in 20 ms packets."));
        assert!(longer.contains("no longer than 20 ms"));
    }

    #[test]
    fn automatic_choices_follow_the_link_until_an_edit_resets_them() {
        let input = VoiceInput {
            highest: Quality::Uhq,
            shortest: PacketLength::Ms10,
            channel: None,
            adapted: Some((QualityChoice::Auto, None, 1)),
        };
        assert!(
            input
                .describe(QualityChoice::Auto, PacketsChoice::Auto)
                .contains("Standard here in 20 ms")
        );
        assert!(
            input
                .describe(QualityChoice::High, PacketsChoice::Auto)
                .contains("High here in 10 ms")
        );
    }
}
