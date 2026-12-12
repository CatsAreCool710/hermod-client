//! A voice message as a file another program can play: its Opus packets
//! in an Ogg container (RFC 7845).
//!
//! Only reports use this. A recording in a report is a plain file made
//! from what this device played: it holds no key and no signature, so
//! anyone could have made it, and it proves nothing about who spoke.
//!
//! The `ogg` crate writes the pages. The two header packets that RFC
//! 7845 puts before the audio are a few fixed bytes, written here.

use heimdall_proto::SAMPLE_RATE;
use ogg::writing::{PacketWriteEndInfo, PacketWriter};
use opusic_c::SampleRate;

/// The one stream in the file.
const SERIAL: u32 = 1;

/// Samples a player drops at the start: what an Opus encoder puts before
/// the voice at 48 kHz.
const PRE_SKIP: u16 = 312;

/// Packets on one page: a second or more of voice.
const PACKETS_A_PAGE: usize = 50;

/// The longest Opus packet, 120 ms: no believable packet holds more.
const MAX_PACKET_SAMPLES: u64 = 5760;

/// The Opus packets of a voice message as an Ogg Opus file. `None` for
/// no packets, or a packet that is not Opus.
pub fn file(packets: &[Vec<u8>]) -> Option<Vec<u8>> {
    let last = packets.len().checked_sub(1)?;
    let mut out = Vec::new();
    {
        let mut writer = PacketWriter::new(&mut out);
        let mut head = b"OpusHead".to_vec();
        // Version 1, one channel.
        head.extend_from_slice(&[1, 1]);
        head.extend_from_slice(&PRE_SKIP.to_le_bytes());
        head.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        // No gain, and the channel mapping for mono.
        head.extend_from_slice(&[0, 0, 0]);
        writer
            .write_packet(head, SERIAL, PacketWriteEndInfo::EndPage, 0)
            .ok()?;
        let vendor = b"Heimdall";
        let mut tags = b"OpusTags".to_vec();
        tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        tags.extend_from_slice(vendor);
        // No comments.
        tags.extend_from_slice(&0u32.to_le_bytes());
        writer
            .write_packet(tags, SERIAL, PacketWriteEndInfo::EndPage, 0)
            .ok()?;
        // Each page says how many samples the stream holds up to its
        // end.
        let mut samples = 0u64;
        for (n, packet) in packets.iter().enumerate() {
            let here = opusic_c::utils::get_nb_samples(packet, SampleRate::Hz48000).ok()?;
            samples += (here as u64).min(MAX_PACKET_SAMPLES);
            let end = if n == last {
                PacketWriteEndInfo::EndStream
            } else if n % PACKETS_A_PAGE == PACKETS_A_PAGE - 1 {
                PacketWriteEndInfo::EndPage
            } else {
                PacketWriteEndInfo::NormalPacket
            };
            writer
                .write_packet(packet.clone(), SERIAL, end, samples)
                .ok()?;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Opus packet of one 20 ms frame: its first byte says so.
    fn packet(fill: u8) -> Vec<u8> {
        let mut packet = vec![0x08];
        packet.extend_from_slice(&[fill; 40]);
        packet
    }

    #[test]
    fn a_voice_message_is_written_as_an_ogg_opus_file() {
        let packets: Vec<Vec<u8>> = (0..120).map(packet).collect();
        let file = file(&packets).unwrap();
        assert!(file.starts_with(b"OggS"));

        let mut reader = ogg::reading::PacketReader::new(std::io::Cursor::new(&file));
        let head = reader.read_packet_expected().unwrap();
        assert!(head.data.starts_with(b"OpusHead"));
        assert_eq!(head.data.len(), 19);
        // One channel, and 48 kHz.
        assert_eq!(head.data[9], 1);
        assert_eq!(head.data[12..16], 48_000u32.to_le_bytes());
        let tags = reader.read_packet_expected().unwrap();
        assert!(tags.data.starts_with(b"OpusTags"));
        let mut read = Vec::new();
        let mut samples = 0;
        while let Some(packet) = reader.read_packet().unwrap() {
            samples = packet.absgp_page();
            assert_eq!(packet.last_in_stream(), read.len() == 119);
            read.push(packet.data);
        }
        assert_eq!(read, packets);
        // 120 packets of 20 ms at 48 kHz.
        assert_eq!(samples, 120 * 960);
    }

    #[test]
    fn nothing_is_written_for_what_is_not_a_voice_message() {
        assert_eq!(file(&[]), None);
        assert_eq!(file(&[Vec::new()]), None);
    }
}
