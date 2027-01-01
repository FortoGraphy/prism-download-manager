//! Bodies a server compressed although the engine asked it not to (#290).
//!
//! Every request says `Accept-Encoding: identity`, so ranges, several connections and resume
//! all count the file's own bytes. Some servers send `Content-Encoding: gzip` anyway (Overwolf's
//! installers come from storage that keeps them gzipped): the saved file was then the compressed
//! one, and an `.exe` wouldn't start ("Unsupported 16-Bit Application"). The download still runs
//! over the bytes as sent (that is what the ranges count) and the finished file is decoded into
//! a copy that takes its place, as a browser would have done while saving it.

use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

/// A `Content-Encoding` the engine undoes once the file is complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Coding {
    Gzip,
    Deflate,
}

impl Coding {
    /// From a `Content-Encoding` value: `gzip`, `x-gzip` or `deflate`. `None` for `identity`, for
    /// codings this can't undo (`br`, `zstd`) and for several codings stacked on each other.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let mut codings = value
            .split(',')
            .map(|c| c.trim().to_ascii_lowercase())
            .filter(|c| !c.is_empty() && c != "identity");
        let coding = codings.next()?;
        if codings.next().is_some() {
            return None;
        }
        match coding.as_str() {
            "gzip" | "x-gzip" => Some(Self::Gzip),
            "deflate" => Some(Self::Deflate),
            _ => None,
        }
    }
}

/// A file meant to stay compressed: a `.gz` archive that a server also marks with
/// `Content-Encoding: gzip`. Browsers keep those as they are, so does Prism.
pub(crate) fn stays_encoded(final_path: &Path) -> bool {
    final_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "gz" | "tgz" | "gzip" | "svgz"
            )
        })
}

/// What [`decode_copy`] made of a finished download.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decoded {
    /// The decoded file, written next to the download; the caller places it and then removes
    /// the download.
    Copy { path: PathBuf, size: u64 },
    /// The bytes aren't in that coding after all: the download is used as it is.
    AsIs,
}

/// Decodes `src` into a new file next to it (`<src>.decoded`), leaving `src` untouched, so a
/// failure after this (checksum, rename) still finds the download as it was.
///
/// Gzip starts with a fixed mark, so a file that has it and still doesn't unpack (cut off, a
/// wrong CRC) is broken: that is an error, as it is in a browser. Deflate has no such mark, so
/// bytes that don't inflate cleanly, or leave input over, are taken as not deflated and kept.
pub(crate) fn decode_copy(src: &Path, coding: Coding) -> io::Result<Decoded> {
    let mut head = [0u8; 2];
    let read = read_up_to(&mut File::open(src)?, &mut head)?;
    let looks_right = match coding {
        Coding::Gzip => read == 2 && head == [0x1f, 0x8b],
        Coding::Deflate => read > 0,
    };
    if !looks_right {
        tracing::info!(
            "{}: sent as {coding:?} but not in that format, kept as it is",
            src.display()
        );
        return Ok(Decoded::AsIs);
    }
    let dst = with_suffix(src, ".decoded");
    match decode_to(src, &dst, coding, head) {
        Ok(size) => Ok(Decoded::Copy { path: dst, size }),
        Err(e) => {
            let _ = std::fs::remove_file(&dst);
            let bad_data = matches!(
                e.kind(),
                io::ErrorKind::InvalidData
                    | io::ErrorKind::InvalidInput
                    | io::ErrorKind::UnexpectedEof
            );
            // Reading or writing went wrong (a full disk): that is the error, whatever the data.
            if !bad_data {
                return Err(e);
            }
            if coding == Coding::Gzip {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "the server sent it gzip-compressed and it doesn't unpack, so it may be damaged ({e})"
                    ),
                ));
            }
            tracing::warn!(
                "{}: could not undo the server's {coding:?} encoding ({e}), kept as it is",
                src.display()
            );
            Ok(Decoded::AsIs)
        }
    }
}

fn decode_to(src: &Path, dst: &Path, coding: Coding, head: [u8; 2]) -> io::Result<u64> {
    let input = BufReader::new(File::open(src)?);
    let mut out = BufWriter::new(File::create(dst)?);
    // The `bufread` decoders stop exactly at the end of the stream, so what is left can be told.
    let size = match coding {
        // Several gzip members one after another are one file.
        Coding::Gzip => io::copy(&mut flate2::bufread::MultiGzDecoder::new(input), &mut out)?,
        // "deflate" is meant to be zlib-wrapped; some servers send raw deflate.
        Coding::Deflate if is_zlib_header(head) => {
            let mut d = flate2::bufread::ZlibDecoder::new(input);
            let size = io::copy(&mut d, &mut out)?;
            nothing_left(d.get_mut())?;
            size
        }
        Coding::Deflate => {
            let mut d = flate2::bufread::DeflateDecoder::new(input);
            let size = io::copy(&mut d, &mut out)?;
            nothing_left(d.get_mut())?;
            size
        }
    };
    out.flush()?;
    out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    crate::nothing_lost(dst)?;
    Ok(size)
}

/// Bytes after the end of a deflate stream mean the file wasn't one stream of deflate.
fn nothing_left(rest: &mut impl BufRead) -> io::Result<()> {
    if rest.fill_buf()?.is_empty() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "data left after the end of the stream",
        ))
    }
}

/// RFC 1950: deflate (method 8) and a header checksum that divides by 31.
fn is_zlib_header(h: [u8; 2]) -> bool {
    h[0] & 0x0f == 8 && (u16::from(h[0]) << 8 | u16::from(h[1])) % 31 == 0
}

fn read_up_to(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};

    /// A phone's full storage keeps only a part of what is unpacked, and says that it has it all.
    #[test]
    fn a_file_unpacked_onto_a_full_drive_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.txt.prismpart");
        std::fs::write(&src, encode("gzip", &sample())).unwrap();
        crate::pretend::full(dir.path(), true);
        let lost = decode_copy(&src, Coding::Gzip).unwrap_err();
        assert_eq!(lost.kind(), io::ErrorKind::StorageFull);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        crate::pretend::full(dir.path(), false);
        assert!(matches!(
            decode_copy(&src, Coding::Gzip).unwrap(),
            Decoded::Copy { .. }
        ));
    }

    fn sample() -> Vec<u8> {
        let mut v = b"MZ\x90\x00".to_vec();
        v.extend((0..200_000u32).map(|i| (i % 251) as u8));
        v
    }

    fn encode(coding: &str, data: &[u8]) -> Vec<u8> {
        match coding {
            "gzip" => {
                let mut e = GzEncoder::new(Vec::new(), Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
            "zlib" => {
                let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
            _ => {
                let mut e = DeflateEncoder::new(Vec::new(), Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
        }
    }

    #[test]
    fn reads_the_header() {
        assert_eq!(Coding::parse("gzip"), Some(Coding::Gzip));
        assert_eq!(Coding::parse(" X-GZIP "), Some(Coding::Gzip));
        assert_eq!(Coding::parse("deflate"), Some(Coding::Deflate));
        assert_eq!(Coding::parse("identity"), None);
        assert_eq!(Coding::parse(""), None);
        assert_eq!(Coding::parse("br"), None);
        assert_eq!(Coding::parse("gzip, br"), None);
        assert_eq!(Coding::parse("identity, gzip"), Some(Coding::Gzip));
    }

    #[test]
    fn archives_stay_compressed() {
        assert!(stays_encoded(Path::new("linux-6.1.tar.gz")));
        assert!(stays_encoded(Path::new("data.TGZ")));
        assert!(!stays_encoded(Path::new("OverwolfInstaller.exe")));
        assert!(!stays_encoded(Path::new("setup.msi")));
        assert!(!stays_encoded(Path::new("noext")));
    }

    #[test]
    fn decodes_into_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let data = sample();
        for (coding, kind) in [
            (Coding::Gzip, "gzip"),
            (Coding::Deflate, "zlib"),
            (Coding::Deflate, "raw"),
        ] {
            let p = dir.path().join(format!("{kind}.exe"));
            let encoded = encode(kind, &data);
            std::fs::write(&p, &encoded).unwrap();
            let copy = with_suffix(&p, ".decoded");
            assert_eq!(
                decode_copy(&p, coding).unwrap(),
                Decoded::Copy {
                    path: copy.clone(),
                    size: data.len() as u64
                },
                "{kind}"
            );
            assert_eq!(std::fs::read(&copy).unwrap(), data, "{kind}");
            // The download itself is untouched until the copy is placed.
            assert_eq!(std::fs::read(&p).unwrap(), encoded, "{kind}");
        }
        // Two gzip members are one file.
        let p = dir.path().join("two.bin");
        let mut two = encode("gzip", b"hello ");
        two.extend(encode("gzip", b"world"));
        std::fs::write(&p, two).unwrap();
        let Decoded::Copy { path, size } = decode_copy(&p, Coding::Gzip).unwrap() else {
            panic!("not decoded");
        };
        assert_eq!(size, 11);
        assert_eq!(std::fs::read(path).unwrap(), b"hello world");
    }

    #[test]
    fn a_wrong_header_keeps_the_file() {
        let dir = tempfile::tempdir().unwrap();
        // Labelled gzip but plain bytes.
        let p = dir.path().join("plain.exe");
        std::fs::write(&p, sample()).unwrap();
        assert_eq!(decode_copy(&p, Coding::Gzip).unwrap(), Decoded::AsIs);
        assert_eq!(std::fs::read(&p).unwrap(), sample());
        assert!(!with_suffix(&p, ".decoded").exists());
        // Labelled deflate but plain bytes: either not deflate at all, or a stream that ends
        // early and leaves input over. Kept either way.
        assert_eq!(decode_copy(&p, Coding::Deflate).unwrap(), Decoded::AsIs);
        assert!(!with_suffix(&p, ".decoded").exists());
        let p = dir.path().join("tail.bin");
        let mut tail = encode("raw", b"short stream");
        tail.extend_from_slice(b"and then bytes that aren't part of it");
        std::fs::write(&p, &tail).unwrap();
        assert_eq!(decode_copy(&p, Coding::Deflate).unwrap(), Decoded::AsIs);
        assert_eq!(std::fs::read(&p).unwrap(), tail);
        // Empty.
        let p = dir.path().join("empty");
        std::fs::write(&p, b"").unwrap();
        assert_eq!(decode_copy(&p, Coding::Gzip).unwrap(), Decoded::AsIs);
        assert_eq!(decode_copy(&p, Coding::Deflate).unwrap(), Decoded::AsIs);
    }

    #[test]
    fn a_broken_gzip_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // The gzip mark, then cut off: the download is broken, not plain bytes.
        let p = dir.path().join("broken.exe");
        let mut broken = encode("gzip", &sample());
        broken.truncate(500);
        std::fs::write(&p, &broken).unwrap();
        let e = decode_copy(&p, Coding::Gzip).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(e.to_string().contains("gzip"), "{e}");
        assert_eq!(std::fs::read(&p).unwrap(), broken);
        assert!(!with_suffix(&p, ".decoded").exists());
        // A wrong checksum at the end.
        let p = dir.path().join("crc.exe");
        let mut crc = encode("gzip", &sample());
        let n = crc.len();
        crc[n - 8] ^= 0xff;
        std::fs::write(&p, &crc).unwrap();
        assert!(decode_copy(&p, Coding::Gzip).is_err());
        assert!(!with_suffix(&p, ".decoded").exists());
    }
}
