//! The decompressors in front of the tar reader. Each is one `Read` of the
//! decompressed bytes, so the checks behind it do not depend on the format.

use std::fmt;
use std::io::{self, Read};

use bzip2::bufread::BzDecoder;
use flate2::bufread::GzDecoder;
use lzma_rust2::XzReader;
use ruzstd::decoding::errors::FrameDecoderError;
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};

use super::format::Format;

/// What xz may ask for as a dictionary, in KiB. The 32-bit limit is lower
/// because what a package unpacks to is held in memory beside it.
const XZ_MEMORY_KIB: u32 = if usize::BITS < 64 { 256 * 1024 } else { 1024 * 1024 };

pub(super) enum Decoder<'a> {
    Plain(&'a [u8]),
    Xz(Box<XzReader<&'a [u8]>>),
    Members(Members<'a>),
}

impl<'a> Decoder<'a> {
    /// `format` must be one that a tar archive is made in, not `Zip`.
    pub(super) fn new(format: Format, bytes: &'a [u8]) -> io::Result<Self> {
        Ok(match format {
            Format::Xz => Self::Xz(Box::new(XzReader::new_mem_limit(bytes, true, XZ_MEMORY_KIB))),
            Format::Gzip | Format::Bzip2 | Format::Zstd => {
                Self::Members(Members::new(format, bytes)?)
            }
            Format::Tar | Format::Zip => Self::Plain(bytes),
        })
    }
}

impl Read for Decoder<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(bytes) => bytes.read(buf),
            Self::Xz(decoder) => decoder.read(buf),
            Self::Members(members) => members.read(buf),
        }
    }
}

enum Member<'a> {
    Gzip(GzDecoder<&'a [u8]>),
    Bzip2(BzDecoder<&'a [u8]>),
    Zstd(Box<StreamingDecoder<&'a [u8], FrameDecoder>>),
}

/// The streams of a file that holds several, as `pbzip2`, `pzstd` and
/// `cat a.gz b.gz` write them, read as one. A decoder that stops after its
/// first stream would leave the rest of a tar unread, and the tar reader
/// takes the end of its input between two entries for the end of the archive.
/// Only zeros may follow the last stream; anything else is an error.
pub(super) struct Members<'a> {
    format: Format,
    current: Option<Member<'a>>,
}

impl<'a> Members<'a> {
    fn new(format: Format, bytes: &'a [u8]) -> io::Result<Self> {
        let current = Some(first(format, bytes)?);
        Ok(Self { format, current })
    }
}

fn invalid(message: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn first(format: Format, bytes: &[u8]) -> io::Result<Member<'_>> {
    next(format, bytes)?
        .ok_or_else(|| invalid(format!("the file holds no {} stream", name(format))))
}

fn name(format: Format) -> &'static str {
    match format {
        Format::Gzip => "gzip",
        Format::Bzip2 => "bzip2",
        _ => "zstd",
    }
}

const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

/// The stream that starts `rest`, or `None` if only zeros are left.
fn next(format: Format, mut rest: &[u8]) -> io::Result<Option<Member<'_>>> {
    if rest.iter().all(|byte| *byte == 0) {
        return Ok(None);
    }
    if format == Format::Zstd {
        // Frames that a reader skips: a 4 byte magic number 0x184D2A50 to 5F
        // and the size of the data.
        while let [first @ 0x50..=0x5f, 0x2a, 0x4d, 0x18, size @ ..] = rest {
            let _ = first;
            let Some((size, after)) = size.split_first_chunk::<4>() else {
                return Err(invalid("a zstd skippable frame is cut off"));
            };
            let size = u32::from_le_bytes(*size) as usize;
            rest = after.get(size..).ok_or_else(|| invalid("a zstd skippable frame is cut off"))?;
            if rest.iter().all(|byte| *byte == 0) {
                return Ok(None);
            }
        }
    }
    let starts = match format {
        Format::Gzip => rest.starts_with(&[0x1f, 0x8b]),
        Format::Bzip2 => rest.starts_with(b"BZh"),
        _ => rest.starts_with(&ZSTD_MAGIC),
    };
    if !starts {
        let kind = name(format);
        return Err(invalid(format!(
            "after the {kind} stream there is data that is not another {kind} stream"
        )));
    }
    Ok(Some(match format {
        Format::Gzip => Member::Gzip(GzDecoder::new(rest)),
        Format::Bzip2 => Member::Bzip2(BzDecoder::new(rest)),
        _ => Member::Zstd(Box::new(StreamingDecoder::new(rest).map_err(zstd_header_error)?)),
    }))
}

fn zstd_header_error(error: FrameDecoderError) -> io::Error {
    match error {
        FrameDecoderError::WindowSizeTooBig { requested, max } => io::Error::new(
            io::ErrorKind::OutOfMemory,
            format!("a zstd window of {requested} bytes, where fracht allows {max}"),
        ),
        FrameDecoderError::ReadFrameHeaderError(_) | FrameDecoderError::FrameHeaderError(_) => {
            invalid(format!("the zstd frame header is damaged or needs a dictionary: {error}"))
        }
        other => io::Error::new(io::ErrorKind::InvalidData, other),
    }
}

impl Member<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Gzip(decoder) => decoder.read(buf),
            Self::Bzip2(decoder) => decoder.read(buf),
            Self::Zstd(decoder) => decoder.read(buf),
        }
    }
}

impl<'a> Member<'a> {
    /// Checks what a stream only knows once it was read to its end, and
    /// returns what follows it.
    fn end(self) -> io::Result<&'a [u8]> {
        match self {
            Self::Gzip(decoder) => Ok(*decoder.get_ref()),
            Self::Bzip2(decoder) => Ok(*decoder.get_ref()),
            Self::Zstd(decoder) => {
                let (rest, frame) = decoder.into_parts();
                // ruzstd reads the content checksum of a frame but does not compare it.
                match (frame.get_checksum_from_data(), frame.get_calculated_checksum()) {
                    (Some(stored), Some(calculated)) if stored != calculated => {
                        Err(invalid("the zstd checksum does not match"))
                    }
                    _ => Ok(rest),
                }
            }
        }
    }
}

impl Read for Members<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let Some(current) = self.current.as_mut() else { return Ok(0) };
            let read = current.read(buf)?;
            if read > 0 || buf.is_empty() {
                return Ok(read);
            }
            let rest = self.current.take().map_or(Ok(&[][..]), Member::end)?;
            self.current = next(self.format, rest)?;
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
}

#[cfg(test)]
impl<R> Bounded<R> {
    fn into_inner(self) -> R {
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
