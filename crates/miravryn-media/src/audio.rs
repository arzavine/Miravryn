//! Encoded audio demux and FFmpeg decoding. Audio configuration is carried out-of-band.
use std::io::{ErrorKind, Read};

use ffmpeg_next as ffmpeg;
use ffmpeg_next::ffi;
use miravryn_protocol::{AudioCodec, CodecHeader, CodecId, MAX_AUDIO_PACKET_SIZE, PacketHeader};

use crate::MediaError;
pub use crate::playback::{AudioOutput, AudioOutputConfig};

pub const AUDIO_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: i32 = 2;
pub(crate) const MEDIA_TIME_BASE: ffmpeg::Rational = ffmpeg::Rational(1, 1_000_000);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioHeader {
    Enabled(AudioCodec),
    Unavailable,
    ConfigError,
}

#[derive(Debug)]
pub struct AudioPacket {
    pub pts_us: Option<i64>,
    pub data: Vec<u8>,
}

pub fn read_audio_header(reader: &mut impl Read) -> Result<AudioHeader, MediaError> {
    match CodecHeader::read_from(reader)? {
        CodecId::Audio(codec) => Ok(AudioHeader::Enabled(codec)),
        CodecId::Disabled => Ok(AudioHeader::Unavailable),
        CodecId::ConfigError => Ok(AudioHeader::ConfigError),
        CodecId::Video(_) => Err(MediaError::Audio(
            "received a video codec on the audio socket".into(),
        )),
    }
}

pub fn read_audio_packet(
    reader: &mut impl Read,
    codec: AudioCodec,
) -> Result<Option<AudioPacket>, MediaError> {
    let Some(header) = PacketHeader::read_from(reader, MAX_AUDIO_PACKET_SIZE)? else {
        return Ok(None);
    };
    let PacketHeader::Media(header) = header else {
        return Err(MediaError::Audio(
            "unexpected video SESSION packet on audio socket".into(),
        ));
    };
    let mut data = vec![0; header.size as usize];
    reader.read_exact(&mut data).map_err(|error| {
        if error.kind() == ErrorKind::UnexpectedEof {
            MediaError::Audio("truncated audio payload".into())
        } else {
            error.into()
        }
    })?;
    if header.flags.is_config {
        validate_config(codec, &data)?;
    } else if codec == AudioCodec::Raw && !data.len().is_multiple_of(4) {
        return Err(MediaError::Audio(
            "misaligned stereo S16LE audio packet".into(),
        ));
    }
    Ok(Some(AudioPacket {
        pts_us: header.pts_us.map(|pts| pts as i64),
        data,
    }))
}

fn validate_config(codec: AudioCodec, data: &[u8]) -> Result<(), MediaError> {
    let valid = match codec {
        AudioCodec::Opus => data.len() >= 19 && data.starts_with(b"OpusHead") && data[9] == 2,
        AudioCodec::Aac => (2..=256).contains(&data.len()),
        AudioCodec::Flac => data.len() == 34,
        AudioCodec::Raw => false,
    };
    if !valid {
        return Err(MediaError::Audio(format!(
            "invalid {} configuration packet",
            codec.as_str()
        )));
    }
    Ok(())
}

pub(crate) fn audio_id(codec: AudioCodec) -> ffmpeg::codec::Id {
    use ffmpeg::codec::Id;
    match codec {
        AudioCodec::Opus => Id::OPUS,
        AudioCodec::Aac => Id::AAC,
        AudioCodec::Flac => Id::FLAC,
        AudioCodec::Raw => Id::PCM_S16LE,
    }
}

pub(crate) fn audio_parameters(
    codec: AudioCodec,
    config: &[u8],
) -> Result<ffmpeg::codec::Parameters, MediaError> {
    if codec != AudioCodec::Raw {
        validate_config(codec, config)?;
    }
    let mut params = ffmpeg::codec::Parameters::new();
    // SAFETY: Parameters owns a fresh AVCodecParameters. The default stereo layout requires no external allocation.
    unsafe {
        let raw = &mut *params.as_mut_ptr();
        raw.codec_type = ffi::AVMediaType::AVMEDIA_TYPE_AUDIO;
        raw.codec_id = audio_id(codec).into();
        raw.sample_rate = AUDIO_RATE as i32;
        ffi::av_channel_layout_default(&mut raw.ch_layout, AUDIO_CHANNELS);
        match codec {
            AudioCodec::Raw => {
                raw.format = ffi::AVSampleFormat::AV_SAMPLE_FMT_S16 as i32;
                raw.bits_per_coded_sample = 16;
                raw.block_align = 4;
                raw.bit_rate = i64::from(AUDIO_RATE) * 32;
            }
            AudioCodec::Opus => {
                raw.initial_padding = i32::from(u16::from_le_bytes([config[10], config[11]]));
                raw.seek_preroll = 3840;
            }
            AudioCodec::Aac => raw.frame_size = 1024,
            AudioCodec::Flac => raw.bits_per_raw_sample = 16,
        }
    }
    set_extradata(&mut params, config)?;
    Ok(params)
}

pub(crate) fn set_extradata(
    params: &mut ffmpeg::codec::Parameters,
    data: &[u8],
) -> Result<(), MediaError> {
    if data.is_empty() {
        return Ok(());
    }
    let len = i32::try_from(data.len())
        .map_err(|_| MediaError::Recording("extradata too large".into()))?;
    // SAFETY: libavcodec takes ownership of av_mallocz storage including zero padding. No references
    // to previous extradata escape. data and the freshly allocated destination cannot overlap.
    unsafe {
        let alloc =
            ffi::av_mallocz(data.len() + ffi::AV_INPUT_BUFFER_PADDING_SIZE as usize).cast::<u8>();
        if alloc.is_null() {
            return Err(MediaError::FfmpegInit("extradata allocation failed".into()));
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), alloc, data.len());
        let raw = &mut *params.as_mut_ptr();
        ffi::av_free(raw.extradata.cast());
        raw.extradata = alloc;
        raw.extradata_size = len;
    }
    Ok(())
}

pub struct AudioDecoder {
    decoder: ffmpeg::decoder::Audio,
    frame: ffmpeg::frame::Audio,
}

impl std::fmt::Debug for AudioDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioDecoder").finish_non_exhaustive()
    }
}

impl AudioDecoder {
    pub fn open(codec: AudioCodec, config: &[u8]) -> Result<Self, MediaError> {
        ffmpeg::init().map_err(audio_error)?;
        let params = audio_parameters(codec, config)?;
        let mut decoder = ffmpeg::codec::Context::from_parameters(params)
            .map_err(audio_error)?
            .decoder();
        decoder.set_packet_time_base(MEDIA_TIME_BASE);
        Ok(Self {
            decoder: decoder.audio().map_err(audio_error)?,
            frame: ffmpeg::frame::Audio::empty(),
        })
    }

    pub fn decode(
        &mut self,
        packet: &AudioPacket,
        mut emit: impl FnMut(&ffmpeg::frame::Audio) -> Result<(), MediaError>,
    ) -> Result<(), MediaError> {
        let mut encoded = ffmpeg::Packet::copy(&packet.data);
        encoded.set_pts(packet.pts_us);
        encoded.set_dts(packet.pts_us);
        match self.decoder.send_packet(&encoded) {
            Ok(()) => {}
            Err(error) if error == again() => {
                self.drain(&mut emit)?;
                self.decoder.send_packet(&encoded).map_err(audio_error)?;
            }
            Err(error) => return Err(audio_error(error)),
        }
        self.drain(&mut emit)
    }

    pub fn flush(
        &mut self,
        mut emit: impl FnMut(&ffmpeg::frame::Audio) -> Result<(), MediaError>,
    ) -> Result<(), MediaError> {
        self.decoder.send_eof().map_err(audio_error)?;
        self.drain(&mut emit)
    }

    fn drain(
        &mut self,
        emit: &mut impl FnMut(&ffmpeg::frame::Audio) -> Result<(), MediaError>,
    ) -> Result<(), MediaError> {
        loop {
            match self.decoder.receive_frame(&mut self.frame) {
                Ok(()) => emit(&self.frame)?,
                Err(error) if error == ffmpeg::Error::Eof || error == again() => return Ok(()),
                Err(error) => return Err(audio_error(error)),
            }
        }
    }
}

fn again() -> ffmpeg::Error {
    ffmpeg::Error::Other { errno: ffi::EAGAIN }
}

pub(crate) fn audio_error(error: impl std::fmt::Display) -> MediaError {
    MediaError::Audio(error.to_string())
}
