//! The decompressors in front of the tar reader. Each is one `Read` of the
//! decompressed bytes, so the checks behind it do not depend on the format.

use std::fmt;
use std::io::{self, Read};

use bzip2_rs::DecoderReader;
use flate2::read::GzDecoder;
use lzma_rust2::XzReader;
use ruzstd::decoding::errors::FrameDecoderError;
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};

use super::format::Format;

/// What xz may ask for as a dictionary, in KiB. The 32-bit limit is lower
/// because what a package unpacks to is held in memory beside it.
const XZ_MEMORY_KIB: u32 = if usize::BITS < 64 { 256 * 1024 } else { 1024 * 1024 };

pub(super) enum Decoder<'a> {
    Plain(&'a [u8]),
    Gzip(GzDecoder<&'a [u8]>),
    Xz(Box<XzReader<&'a [u8]>>),
    Bzip2(Box<DecoderReader<&'a [u8]>>),
    Zstd(Box<StreamingDecoder<&'a [u8], FrameDecoder>>),
}

impl<'a> Decoder<'a> {
    /// `format` must be one that a tar archive is made in, not `Zip`.
    pub(super) fn new(format: Format, bytes: &'a [u8]) -> io::Result<Self> {
        Ok(match format {
            Format::Gzip => Self::Gzip(GzDecoder::new(bytes)),
            Format::Xz => Self::Xz(Box::new(XzReader::new_mem_limit(bytes, true, XZ_MEMORY_KIB))),
            Format::Bzip2 => Self::Bzip2(Box::new(DecoderReader::new(bytes))),
            Format::Zstd => {
                Self::Zstd(Box::new(StreamingDecoder::new(bytes).map_err(zstd_header_error)?))
            }
            Format::Tar | Format::Zip => Self::Plain(bytes),
        })
    }

    /// Checks what the decoder only knows once everything was read. Call it
    /// after the stream has been read to its end.
    pub(super) fn finish(self) -> io::Result<()> {
        let Self::Zstd(decoder) = self else { return Ok(()) };
        // ruzstd reads the content checksum of a frame but does not compare it.
        let decoder = decoder.into_frame_decoder();
        match (decoder.get_checksum_from_data(), decoder.get_calculated_checksum()) {
            (Some(stored), Some(calculated)) if stored != calculated => {
                Err(io::Error::new(io::ErrorKind::InvalidData, "the zstd checksum does not match"))
            }
            _ => Ok(()),
        }
    }
}

fn zstd_header_error(error: FrameDecoderError) -> io::Error {
    match error {
        FrameDecoderError::WindowSizeTooBig { requested, max } => io::Error::new(
            io::ErrorKind::OutOfMemory,
            format!("a zstd window of {requested} bytes, where fracht allows {max}"),
        ),
        other => io::Error::new(io::ErrorKind::InvalidData, other),
    }
}

impl Read for Decoder<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(bytes) => bytes.read(buf),
            Self::Gzip(decoder) => decoder.read(buf),
            Self::Xz(decoder) => decoder.read(buf),
            Self::Bzip2(decoder) => decoder.read(buf),
            Self::Zstd(decoder) => decoder.read(buf),
        }
    }
}

/// The error of a stream that is longer than its bound.
#[derive(Debug)]
pub(super) struct Overflow;

impl fmt::Display for Overflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the decompressed data is longer than the limit")
    }
}

impl std::error::Error for Overflow {}

pub(super) fn is_overflow(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Overflow>())
}

/// Fails with [`Overflow`] when the stream is longer than `left` bytes. It
/// reads at most one byte too many from the decoder, so a decompression
/// bomb is stopped while it is being decoded, not measured afterwards.
pub(super) struct Bounded<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Bounded<R> {
    pub(super) fn new(inner: R, bound: u64) -> Self {
        Self { inner, left: bound }
    }

    pub(super) fn into_inner(self) -> R {
        self.inner
    }
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let allowed = usize::try_from(self.left.saturating_add(1)).unwrap_or(usize::MAX);
        let want = buf.len().min(allowed);
        let Some(window) = buf.get_mut(..want) else { return Ok(0) };
        let read = self.inner.read(window)?;
        match self.left.checked_sub(read as u64) {
            Some(left) => {
                self.left = left;
                Ok(read)
            }
            None => Err(io::Error::other(Overflow)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_of_exactly_the_bound_passes_and_one_byte_more_does_not() {
        let mut out = Vec::new();
        assert_eq!(Bounded::new(&[1u8; 10][..], 10).read_to_end(&mut out).unwrap(), 10);
        let error = Bounded::new(&[1u8; 11][..], 10).read_to_end(&mut out).unwrap_err();
        assert!(is_overflow(&error));
    }

    #[test]
    fn an_endless_stream_is_cut_after_one_read_past_the_bound() {
        struct Zeros(u64);
        impl Read for Zeros {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.0 += buf.len() as u64;
                buf.fill(0);
                Ok(buf.len())
            }
        }
        let mut source = Bounded::new(Zeros(0), 100);
        let error = io::copy(&mut source, &mut io::sink()).unwrap_err();
        assert!(is_overflow(&error));
        assert!(source.into_inner().0 <= 100 + 8 * 1024 + 1, "decoded far past the bound");
    }
}
