//! Ogg Opus, a clip as the file a browser plays: Opus packets of 20 ms at
//! 48 kHz in Ogg pages, an `OpusHead` and an `OpusTags` header before them
//! ([RFC 7845](https://www.rfc-editor.org/rfc/rfc7845)).
use crate::prelude::*;

/// Encodes a clip as Ogg Opus and decodes one back, for
/// [`AudioClip::into_ogg_opus`] and [`AudioClip::into_pcm`].
pub(crate) struct OggOpus;

impl OggOpus {
	/// The bitrate a clip is encoded at, about 4 KB a second, clear for
	/// voice and the tones beside it.
	const BITRATE: i32 = 32_000;
	/// Samples per channel in a packet, 20 ms at 48 kHz.
	const PACKET: usize = 960;
	/// The most samples per channel a packet decodes to, 120 ms.
	const MAX_DECODED: usize = 5760;
	/// Packets a page holds at most, a second of sound.
	const PAGE_PACKETS: usize = 50;
	/// The stream's serial number: a file holds one stream, so any number
	/// serves, and a fixed one keeps two encodes of one clip byte equal.
	const SERIAL: u32 = 1;

	/// `frame` encoded at 48 kHz in one channel, or two where it has more.
	///
	/// ## Errors
	///
	/// Errors as [`AudioClip::into_format`] does, and when libopus fails.
	pub(crate) fn encode(frame: AudioFrame) -> Result<Vec<u8>> {
		let channels = frame.format.channels.clamp(1, 2);
		let frame = AudioClip::Pcm(frame)
			.into_format(AudioFormat::new(48_000, channels))?;
		let mut encoder = opus::Encoder::new(
			48_000,
			if channels == 1 {
				opus::Channels::Mono
			} else {
				opus::Channels::Stereo
			},
			opus::Application::Audio,
		)?;
		encoder.set_bitrate(opus::Bitrate::Bits(Self::BITRATE))?;
		// the encoder's delay, which a decoder skips
		let pre_skip = encoder.get_lookahead()? as usize;
		let channels = channels as usize;
		let frames = frame.samples.len() / channels;
		// padded so the last sound passes through the encoder's delay
		let packets = (frames + pre_skip).div_ceil(Self::PACKET).max(1);
		let mut samples = frame.samples;
		samples.resize(packets * Self::PACKET * channels, 0.);

		let mut writer = OggWriter::default();
		writer.page(&[Self::head(channels as u8, pre_skip as u16)], 0, 0b10);
		writer.page(&[Self::tags()], 0, 0);
		let mut page = Vec::with_capacity(Self::PAGE_PACKETS);
		for (i, chunk) in samples.chunks(Self::PACKET * channels).enumerate() {
			page.push(encoder.encode_vec_float(chunk, 4000)?);
			let last = i + 1 == packets;
			if page.len() == Self::PAGE_PACKETS || last {
				// the last page ends where the sound does, trimming the
				// padding
				let granule = if last {
					pre_skip + frames
				} else {
					(i + 1) * Self::PACKET
				};
				writer.page(
					&page,
					granule as u64,
					if last { 0b100 } else { 0 },
				);
				page.clear();
			}
		}
		writer.bytes.xok()
	}

	/// The samples of an Ogg Opus file, its encoder's delay skipped and its
	/// padding trimmed.
	///
	/// ## Errors
	///
	/// Errors where `bytes` is not Ogg, its first packet no `OpusHead`, or a
	/// packet is malformed.
	pub(crate) fn decode(bytes: &[u8]) -> Result<AudioFrame> {
		let (packets, granule) = OggReader::packets(bytes)?;
		let head = packets
			.first()
			.filter(|head| head.starts_with(b"OpusHead") && head.len() >= 19)
			.ok_or_else(|| bevyhow!("not Ogg Opus: no `OpusHead`"))?;
		let channels = head[9];
		let pre_skip = u16::from_le_bytes([head[10], head[11]]) as usize;
		let mut decoder = opus::Decoder::new(48_000, match channels {
			1 => opus::Channels::Mono,
			2 => opus::Channels::Stereo,
			channels => {
				bevybail!("Ogg Opus of {channels} channels is not decoded here")
			}
		})?;
		let channels = channels as usize;
		let mut samples = Vec::new();
		let mut out = vec![0.; Self::MAX_DECODED * channels];
		// past the head and the tags
		for packet in packets.iter().skip(2) {
			let len = decoder.decode_float(packet, &mut out, false)?;
			samples.extend_from_slice(&out[..len * channels]);
		}
		let end = (granule as usize).saturating_sub(pre_skip) * channels;
		let samples = samples
			.get(pre_skip * channels..)
			.unwrap_or_default()
			.iter()
			.take(end)
			.copied()
			.collect();
		AudioFrame::new(
			AudioFormat::new(48_000, channels as u16),
			samples,
			Instant::now(),
		)
		.xok()
	}

	/// The identification header: version one, the channels, the delay, the
	/// rate the input was, no gain, and the one or two channel mapping.
	fn head(channels: u8, pre_skip: u16) -> Vec<u8> {
		let mut head = b"OpusHead".to_vec();
		head.push(1);
		head.push(channels);
		head.extend_from_slice(&pre_skip.to_le_bytes());
		head.extend_from_slice(&48_000u32.to_le_bytes());
		head.extend_from_slice(&0i16.to_le_bytes());
		head.push(0);
		head
	}

	/// The comment header: the vendor and no comments.
	fn tags() -> Vec<u8> {
		let vendor = b"beet_av";
		let mut tags = b"OpusTags".to_vec();
		tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
		tags.extend_from_slice(vendor);
		tags.extend_from_slice(&0u32.to_le_bytes());
		tags
	}
}

/// Writes one logical stream's pages, each packet whole on one page.
#[derive(Default)]
struct OggWriter {
	bytes: Vec<u8>,
	sequence: u32,
}

impl OggWriter {
	/// A page of `packets`, its granule position `granule` and its header
	/// type `flags`, `0b10` the first page and `0b100` the last.
	fn page(&mut self, packets: &[Vec<u8>], granule: u64, flags: u8) {
		// each packet laced as runs of 255 then the rest, a 255 continuing it
		let lacing = packets
			.iter()
			.flat_map(|packet| {
				core::iter::repeat_n(255u8, packet.len() / 255)
					.chain([(packet.len() % 255) as u8])
			})
			.collect::<Vec<_>>();
		let start = self.bytes.len();
		self.bytes.extend_from_slice(b"OggS");
		self.bytes.push(0);
		self.bytes.push(flags);
		self.bytes.extend_from_slice(&granule.to_le_bytes());
		self.bytes.extend_from_slice(&OggOpus::SERIAL.to_le_bytes());
		self.bytes.extend_from_slice(&self.sequence.to_le_bytes());
		// the checksum, computed with these zero
		self.bytes.extend_from_slice(&[0; 4]);
		self.bytes.push(lacing.len() as u8);
		self.bytes.extend_from_slice(&lacing);
		for packet in packets {
			self.bytes.extend_from_slice(packet);
		}
		let crc = ogg_crc(&self.bytes[start..]);
		self.bytes[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
		self.sequence += 1;
	}
}

/// Reads one logical stream's packets.
struct OggReader;

impl OggReader {
	/// Every packet of `bytes`, joined across pages, and the last page's
	/// granule position.
	fn packets(bytes: &[u8]) -> Result<(Vec<Vec<u8>>, u64)> {
		let mut packets = Vec::new();
		let mut packet = Vec::new();
		let mut granule = 0;
		let mut offset = 0;
		while offset < bytes.len() {
			let header = bytes
				.get(offset..offset + 27)
				.filter(|header| header.starts_with(b"OggS"))
				.ok_or_else(|| bevyhow!("not Ogg: no page at byte {offset}"))?;
			granule = u64::from_le_bytes(header[6..14].try_into()?);
			let count = header[26] as usize;
			let lacing =
				bytes.get(offset + 27..offset + 27 + count).ok_or_else(
					|| bevyhow!("Ogg page at byte {offset} is cut short"),
				)?;
			let mut body = offset + 27 + count;
			for len in lacing {
				let segment =
					bytes.get(body..body + *len as usize).ok_or_else(|| {
						bevyhow!("Ogg page at byte {offset} is cut short")
					})?;
				packet.extend_from_slice(segment);
				body += *len as usize;
				if *len < 255 {
					packets.push(core::mem::take(&mut packet));
				}
			}
			offset = body;
		}
		(packets, granule).xok()
	}
}

/// Ogg's checksum: CRC-32 of polynomial `0x04c11db7`, unreflected, from zero.
fn ogg_crc(bytes: &[u8]) -> u32 {
	const TABLE: [u32; 256] = {
		let mut table = [0; 256];
		let mut i = 0;
		while i < 256 {
			let mut crc = (i as u32) << 24;
			let mut bit = 0;
			while bit < 8 {
				crc = if crc & 0x8000_0000 != 0 {
					(crc << 1) ^ 0x04c1_1db7
				} else {
					crc << 1
				};
				bit += 1;
			}
			table[i] = crc;
			i += 1;
		}
		table
	};
	bytes.iter().fold(0, |crc, byte| {
		(crc << 8) ^ TABLE[((crc >> 24) as u8 ^ byte) as usize]
	})
}

#[cfg(test)]
mod test {
	use super::*;

	/// A 440 Hz tone at 48 kHz in `channels`, `millis` long.
	fn tone(channels: u16, millis: usize) -> AudioFrame {
		let frames = 48 * millis;
		let samples = (0..frames)
			.flat_map(|i| {
				let value = (i as f32 / 48_000.
					* 440. * core::f32::consts::TAU)
					.sin() * 0.5;
				core::iter::repeat_n(value, channels as usize)
			})
			.collect();
		AudioFrame::new(
			AudioFormat::new(48_000, channels),
			samples,
			Instant::now(),
		)
	}

	/// The checksum of a known page, `OggS` alone.
	#[beet_core::test]
	fn checksums_as_ogg_does() {
		// CRC-32/MPEG-2 without its inversions, of "123456789"
		ogg_crc(b"123456789").xpect_eq(0x89a1_897f);
	}

	/// A clip round trips at its length, its pages each checksummed, small
	/// enough to ship.
	#[beet_core::test]
	fn round_trips_a_clip() {
		for channels in [1, 2] {
			let clip = tone(channels, 1500);
			let bytes = OggOpus::encode(clip.clone()).unwrap();
			// 32 kbps, about 4 KB a second, and the headers
			(bytes.len() < 7_000).xpect_true();
			let decoded = OggOpus::decode(&bytes).unwrap();
			decoded.format.xpect_eq(clip.format);
			decoded.samples.len().xpect_eq(clip.samples.len());
			// the tone's level is kept, which a lost delay would halve
			let level = |frame: &AudioFrame| {
				(frame
					.samples
					.iter()
					.map(|sample| sample * sample)
					.sum::<f32>() / frame.samples.len() as f32)
					.sqrt()
			};
			level(&decoded).xpect_close_within(level(&clip), 0.05);
		}
	}

	/// Every page's checksum is the one its bytes give.
	#[beet_core::test]
	fn checksums_every_page() {
		let bytes = OggOpus::encode(tone(1, 2500)).unwrap();
		let mut offset = 0;
		let mut pages = 0;
		while offset < bytes.len() {
			let count = bytes[offset + 26] as usize;
			let body = bytes[offset + 27..offset + 27 + count]
				.iter()
				.map(|len| *len as usize)
				.sum::<usize>();
			let end = offset + 27 + count + body;
			let mut page = bytes[offset..end].to_vec();
			let crc = u32::from_le_bytes(page[22..26].try_into().unwrap());
			page[22..26].copy_from_slice(&[0; 4]);
			ogg_crc(&page).xpect_eq(crc);
			offset = end;
			pages += 1;
		}
		// the head, the tags, and three pages of a second or less
		pages.xpect_eq(5);
	}
}
