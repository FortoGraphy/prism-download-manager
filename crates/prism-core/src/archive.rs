//! Extracting a finished archive (#56, #339, #345): ZIP, 7z, RAR (RAR5 too), tar, and tar packed
//! with gzip, xz, bzip2 or zstd.
//!
//! The files go into a new folder next to the archive, named after it (`photos.zip` →
//! `photos`, or `photos (2)` when that is taken): never into the download folder itself. They
//! are written into a hidden work folder first, which becomes that folder only when everything
//! is out, so a half-extracted folder never shows up and a failure leaves nothing behind.
//!
//! Every entry's path is checked: `..` makes it skip, a root or a drive in front is dropped (as
//! 7-Zip and WinRAR do), and links are skipped (a link is
//! never created, so nothing written later can follow one out of the folder). Nothing is
//! overwritten: two entries with the same name keep both (`a (2).txt`). An archive that would
//! unpack to far more than it weighs, to more files than any real one holds, or to more than the
//! disk has free is stopped.
//!
//! Split archives (`name.part1.rar`…, `name.r00`…, `name.7z.001`…, `name.zip.001`…) are
//! extracted from their first part, and only once every part is there.
//!
//! Encrypted archives try the saved passwords in order ([`extract`]); when none fits the result
//! is [`ExtractError::NeedsPassword`].

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

/// The most entries an archive may have (the Linux kernel's sources have about 90 000).
pub const MAX_ENTRIES: u64 = 1_000_000;
/// An archive may unpack to this many times its own size…
const MAX_RATIO: u64 = 1000;
/// …or to this much, whichever is more.
const MIN_BUDGET: u64 = 1 << 30;
/// Memory a decoder may take (LZMA dictionary, zstd window), in KiB.
const DECODER_MEMORY_KB: u32 = 1 << 20;
/// Threads one 7z extraction may use: the downloads keep the rest.
const SEVEN_Z_THREADS: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZ,
    Rar,
    Tar,
    TarGz,
    TarXz,
    TarBz2,
    TarZst,
}

/// Where a file stands in a split archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// A whole archive, or the first part of a split one: extraction starts here.
    First,
    /// A later part: the set is extracted from `first`.
    Later { first: PathBuf },
}

/// What [`detect`] makes of a file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    pub format: Format,
    pub part: Part,
    /// The folder the files go into: `photos` for `photos.part1.rar` or `photos.tar.gz`.
    pub stem: String,
    /// Numbered parts that are simply the archive cut in pieces (`.7z.001`, `.zip.001`): the
    /// digits of their numbers.
    split_digits: Option<usize>,
}

/// The archive a file name belongs to, if Prism can extract it.
pub fn detect(path: &Path) -> Option<Detected> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let lower = name.to_ascii_lowercase();
    let dir = path.parent().unwrap_or(Path::new(""));
    let found = |format, part, stem: &str, split_digits| {
        let stem = stem.trim();
        Some(Detected {
            format,
            part,
            stem: if stem.is_empty() || stem.starts_with('.') {
                "Extracted".into()
            } else {
                stem.to_string()
            },
            split_digits,
        })
    };

    // A 7z or ZIP cut in pieces: name.7z.001, name.zip.002, …
    if let Some((base, digits)) = lower.rsplit_once('.')
        && digits.len() >= 3
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        let format = if base.ends_with(".7z") {
            Format::SevenZ
        } else if base.ends_with(".zip") {
            Format::Zip
        } else {
            return None;
        };
        let n: u64 = digits.parse().ok()?;
        let base = &name[..base.len()];
        let stem = &base[..base.rfind('.').unwrap_or(base.len())];
        let part = match n {
            0 => return None,
            1 => Part::First,
            _ => Part::Later {
                first: dir.join(format!("{base}.{:0w$}", 1, w = digits.len())),
            },
        };
        return found(format, part, stem, Some(digits.len()));
    }

    // RAR: name.part1.rar, name.part02.rar, … or name.rar with name.r00, name.r01, …
    if let Some(base) = lower.strip_suffix(".rar") {
        if let Some(at) = base.rfind(".part")
            && let digits = &base[at + 5..]
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
        {
            let n: u64 = digits.parse().ok()?;
            let stem = &name[..at];
            let part = match n {
                0 | 1 => Part::First,
                _ => Part::Later {
                    first: dir.join(format!("{stem}.part{:0w$}.rar", 1, w = digits.len())),
                },
            };
            return found(Format::Rar, part, stem, None);
        }
        return found(Format::Rar, Part::First, &name[..base.len()], None);
    }
    if lower.len() > 4
        && let Some(ext) = lower.get(lower.len() - 4..)
        && ext.starts_with(".r")
        && ext[2..].bytes().all(|b| b.is_ascii_digit())
    {
        let stem = &name[..name.len() - 4];
        let first = dir.join(format!("{stem}.rar"));
        return found(Format::Rar, Part::Later { first }, stem, None);
    }

    const ENDINGS: &[(&str, Format)] = &[
        (".tar.gz", Format::TarGz),
        (".tgz", Format::TarGz),
        (".tar.xz", Format::TarXz),
        (".txz", Format::TarXz),
        (".tar.bz2", Format::TarBz2),
        (".tbz2", Format::TarBz2),
        (".tbz", Format::TarBz2),
        (".tar.zst", Format::TarZst),
        (".tar.zstd", Format::TarZst),
        (".tzst", Format::TarZst),
        (".tar", Format::Tar),
        (".zip", Format::Zip),
        (".7z", Format::SevenZ),
    ];
    let (end, format) = ENDINGS.iter().find(|(e, _)| lower.ends_with(e))?;
    found(*format, Part::First, &name[..name.len() - end.len()], None)
}

/// Whether Prism can extract a file of this name ("Extract here", the Download complete window).
pub fn is_archive_name(name: &str) -> bool {
    detect(Path::new(name)).is_some()
}

/// What an extraction gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    /// The new folder with the files.
    pub folder: PathBuf,
    /// Files written.
    pub files: u64,
    /// Entries left out: links, and paths that would land outside the folder.
    pub skipped: u64,
    /// The archive's files (every part of a split one), for "delete after extracting".
    pub parts: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error("{0} isn't an archive Prism can extract")]
    NotAnArchive(String),
    #[error("some parts of the archive are missing: {}", .0.join(", "))]
    MissingParts(Vec<String>),
    /// None of the passwords tried fits (or none was given).
    #[error("the archive needs a password")]
    NeedsPassword,
    /// One password didn't fit; [`extract`] goes on with the next one.
    #[error("wrong password")]
    WrongPassword,
    #[error("not enough free space: the files need {need} bytes, {free} are free")]
    NoSpace { need: u64, free: u64 },
    #[error("the archive unpacks to far more than it weighs, so Prism stopped")]
    TooBig,
    #[error("the archive has more than {MAX_ENTRIES} files")]
    TooManyFiles,
    #[error("the archive is damaged: {0}")]
    Damaged(String),
    #[error("Prism can't extract this archive: {0}")]
    Unsupported(String),
    /// Built without the `rar` feature.
    #[error("this version of Prism can't extract RAR archives")]
    NoRar,
    /// The folders in it are nested too deep, or named too long, for this system.
    #[error("the archive has paths that are too long for this system")]
    LongPath,
    #[error("{0}")]
    Io(io::Error),
}

impl From<io::Error> for ExtractError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            // Every name was made a valid one, so it can only be the length.
            io::ErrorKind::InvalidFilename => ExtractError::LongPath,
            _ => ExtractError::Io(e),
        }
    }
}

impl ExtractError {
    /// A word the UI shows a translated text for.
    pub fn reason(&self) -> &'static str {
        match self {
            ExtractError::NotAnArchive(_) | ExtractError::Unsupported(_) => "unsupported",
            ExtractError::MissingParts(_) => "missingParts",
            ExtractError::NeedsPassword | ExtractError::WrongPassword => "needsPassword",
            ExtractError::NoSpace { .. } => "noSpace",
            ExtractError::TooBig | ExtractError::TooManyFiles => "tooBig",
            ExtractError::Damaged(_) => "damaged",
            ExtractError::LongPath => "longPath",
            ExtractError::NoRar => "noRar",
            ExtractError::Io(_) => "io",
        }
    }
}

type Res<T> = Result<T, ExtractError>;

/// Extracts `archive` (or, for a later part of a split archive, the set it belongs to) into a new
/// folder beside it. An encrypted archive tries `passwords` in order.
pub fn extract(archive: &Path, passwords: &[String]) -> Res<Extracted> {
    let not_one = || ExtractError::NotAnArchive(archive.display().to_string());
    let (first, detected) = whole(archive)?;
    let parent = first.parent().ok_or_else(not_one)?.to_path_buf();
    let parts = parts_of(&first, &detected)?;
    let packed: u64 = parts
        .iter()
        .filter_map(|p| fs::metadata(p).ok())
        .map(|m| m.len())
        .fold(0, u64::saturating_add);
    let job = Job {
        first: &first,
        detected: &detected,
        parts: &parts,
        free: crate::platform::available_space(&parent),
        budget: packed.saturating_mul(MAX_RATIO).max(MIN_BUDGET),
    };
    let named = |e| match e {
        ExtractError::MissingParts(v) if v.is_empty() => {
            ExtractError::MissingParts(vec![next_part_name(&parts)])
        }
        e => e,
    };
    let encrypted = job.encrypted().map_err(named)?;
    let tries: Vec<Option<&str>> = if encrypted {
        passwords.iter().map(|p| Some(p.as_str())).collect()
    } else {
        vec![None]
    };
    for password in tries {
        match job.attempt(&parent, password) {
            Err(ExtractError::WrongPassword) => continue,
            other => return other.map_err(named),
        }
    }
    Err(ExtractError::NeedsPassword)
}

/// The first part of the archive a file belongs to, and what it is.
fn whole(archive: &Path) -> Res<(PathBuf, Detected)> {
    let detected =
        detect(archive).ok_or_else(|| ExtractError::NotAnArchive(archive.display().to_string()))?;
    let first = match &detected.part {
        Part::First => archive.to_path_buf(),
        Part::Later { first } => first.clone(),
    };
    Ok((first, detected))
}

/// A file in an archive, see [`contents`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inside {
    /// Its path in the archive, folders separated by `/`.
    pub path: String,
    /// Unpacked size.
    pub size: u64,
    /// It can't be extracted without a password.
    pub encrypted: bool,
}

/// The files in a ZIP, 7z or RAR (or the set a part belongs to), as the archive lists them:
/// nothing is unpacked. Only a list that is encrypted itself needs one of `passwords`. A tar has
/// no list and would have to be read whole, so it is [`ExtractError::Unsupported`] here.
pub fn contents(archive: &Path, passwords: &[String]) -> Res<Vec<Inside>> {
    let (first, detected) = whole(archive)?;
    let parts = parts_of(&first, &detected)?;
    let job = Job {
        first: &first,
        detected: &detected,
        parts: &parts,
        free: None,
        budget: 0,
    };
    let given = passwords.iter().map(|p| Some(p.as_str()));
    for password in std::iter::once(None).chain(given) {
        match job.list(password) {
            Err(ExtractError::WrongPassword) => continue,
            Err(ExtractError::MissingParts(v)) if v.is_empty() => {
                return Err(ExtractError::MissingParts(vec![next_part_name(&parts)]));
            }
            other => return other,
        }
    }
    Err(ExtractError::NeedsPassword)
}

/// The part after the last one there (RAR names the missing part only by failing).
fn next_part_name(parts: &[PathBuf]) -> String {
    let last = parts
        .last()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = last.to_ascii_lowercase();
    if let Some(base) = lower.strip_suffix(".rar") {
        if let Some(at) = base.rfind(".part")
            && let Ok(n) = base[at + 5..].parse::<u64>()
        {
            let w = base.len() - at - 5;
            return format!("{}.part{:0w$}.rar", &last[..at], n + 1);
        }
        return format!("{}.r00", &last[..base.len()]);
    }
    if let Some(n) = lower
        .get(lower.len().saturating_sub(2)..)
        .and_then(|d| d.parse::<u32>().ok())
        && lower.len() > 4
    {
        return format!("{}{:02}", &last[..last.len() - 2], n + 1);
    }
    last
}

/// Deletes an archive's files (after everything in it was extracted). Windows: an antivirus or a
/// preview may hold one for a moment, so it is tried for a few seconds. Blocking.
pub fn delete_parts(parts: &[PathBuf]) -> io::Result<()> {
    for p in parts {
        let mut tries = 0u64;
        loop {
            match fs::remove_file(p) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    tries += 1;
                    if tries > 10 {
                        return Err(e);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100 * tries));
                }
                _ => break,
            }
        }
    }
    Ok(())
}

/// The files of the archive that starts at `first`, every part there. A part missing (or the
/// first one, when a later part asked) is [`ExtractError::MissingParts`].
fn parts_of(first: &Path, d: &Detected) -> Res<Vec<PathBuf>> {
    let missing = |p: &Path| {
        ExtractError::MissingParts(vec![
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ])
    };
    if !first.is_file() {
        return Err(missing(first));
    }
    let numbered = |make: &dyn Fn(u64) -> PathBuf| {
        (1u64..)
            .map(make)
            .take_while(|p| p.is_file())
            .collect::<Vec<_>>()
    };
    let name = first
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = first.parent().unwrap_or(Path::new(""));
    if let Some(w) = d.split_digits {
        // name.7z.001: the pieces, then a check that the last one is there.
        let base = &name[..name.len() - w - 1];
        let parts = numbered(&|n| dir.join(format!("{base}.{n:0w$}")));
        let next = dir.join(format!("{base}.{:0w$}", parts.len() + 1));
        if !split_complete(d.format, &parts)? {
            return Err(missing(&next));
        }
        return Ok(parts);
    }
    if d.format == Format::Rar {
        let lower = name.to_ascii_lowercase();
        let base = &lower[..lower.len() - 4];
        if let Some(at) = base.rfind(".part")
            && let digits = &base[at + 5..]
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
        {
            let stem = &name[..at];
            let w = digits.len();
            return Ok(numbered(&|n| dir.join(format!("{stem}.part{n:0w$}.rar"))));
        }
        // name.rar, name.r00, name.r01, …: RAR itself finds them; listed here to delete them.
        let stem = &name[..name.len() - 4];
        let mut parts = vec![first.to_path_buf()];
        for n in 0..100u32 {
            let lower_ext = dir.join(format!("{stem}.r{n:02}"));
            let upper_ext = dir.join(format!("{stem}.R{n:02}"));
            match (lower_ext.is_file(), upper_ext.is_file()) {
                (true, _) => parts.push(lower_ext),
                (_, true) => parts.push(upper_ext),
                _ => break,
            }
        }
        return Ok(parts);
    }
    if d.format == Format::Zip {
        // A ZIP spanned over name.z01, name.z02, … (the .zip is its last part).
        let stem = &name[..name.len() - 4];
        if dir.join(format!("{stem}.z01")).is_file() || dir.join(format!("{stem}.Z01")).is_file() {
            return Err(ExtractError::Unsupported(
                "a ZIP split into .z01 parts".into(),
            ));
        }
    }
    Ok(vec![first.to_path_buf()])
}

/// Whether the pieces of a cut 7z or ZIP make the whole archive.
fn split_complete(format: Format, parts: &[PathBuf]) -> Res<bool> {
    let mut joined = Joined::open(parts)?;
    let total = joined.len;
    match format {
        // The start header gives where the archive's last header ends.
        Format::SevenZ => {
            let mut head = [0u8; 32];
            if joined.read_exact(&mut head).is_err() || &head[..6] != b"7z\xBC\xAF\x27\x1C" {
                return Err(ExtractError::Damaged("not a 7z archive".into()));
            }
            let at = u64::from_le_bytes(head[12..20].try_into().unwrap_or_default());
            let size = u64::from_le_bytes(head[20..28].try_into().unwrap_or_default());
            Ok(total >= 32u64.saturating_add(at).saturating_add(size))
        }
        // The end of central directory record sits in the last 64 KiB.
        _ => {
            let from = total.saturating_sub(65_557);
            joined.seek(SeekFrom::Start(from))?;
            let mut tail = Vec::new();
            joined.read_to_end(&mut tail)?;
            Ok(tail.windows(4).any(|w| w == b"PK\x05\x06"))
        }
    }
}

/// One extraction: what's extracted, from where, and the limits.
struct Job<'a> {
    first: &'a Path,
    detected: &'a Detected,
    parts: &'a [PathBuf],
    free: Option<u64>,
    budget: u64,
}

impl Job<'_> {
    fn source(&self) -> Res<Joined> {
        Joined::open(if self.detected.split_digits.is_some() {
            self.parts
        } else {
            &self.parts[..1]
        })
    }

    /// Whether the archive is encrypted (its file list, or the files).
    fn encrypted(&self) -> Res<bool> {
        match self.detected.format {
            Format::Zip => {
                let mut zip =
                    zip::ZipArchive::new(BufReader::new(self.source()?)).map_err(zip_error)?;
                Ok((0..zip.len()).any(|i| zip.by_index_raw(i).is_ok_and(|f| f.encrypted())))
            }
            Format::SevenZ => {
                match sevenz_rust2::Archive::read(
                    &mut BufReader::new(self.source()?),
                    &sevenz_rust2::Password::empty(),
                ) {
                    Ok(a) => Ok((0..a.files.len()).any(|i| a.is_file_encrypted(i))),
                    Err(
                        sevenz_rust2::Error::PasswordRequired
                        | sevenz_rust2::Error::MaybeBadPassword(_),
                    ) => Ok(true),
                    Err(e) => Err(seven_z_error(e, false)),
                }
            }
            Format::Rar => rar::encrypted(self.first),
            _ => Ok(false),
        }
    }

    /// The files, with one password (or none) for the list itself.
    fn list(&self, password: Option<&str>) -> Res<Vec<Inside>> {
        let inside = |name: &str, size, encrypted| Inside {
            path: name.replace('\\', "/"),
            size,
            encrypted,
        };
        let few = |n: usize| match n as u64 <= MAX_ENTRIES {
            true => Ok(()),
            false => Err(ExtractError::TooManyFiles),
        };
        match self.detected.format {
            Format::Zip => {
                let mut zip =
                    zip::ZipArchive::new(BufReader::new(self.source()?)).map_err(zip_error)?;
                few(zip.len())?;
                let mut files = Vec::new();
                for i in 0..zip.len() {
                    let f = zip.by_index_raw(i).map_err(zip_error)?;
                    let name = f
                        .name()
                        .map(|n| n.into_owned())
                        .unwrap_or_else(|_| String::from_utf8_lossy(f.name_raw()).into_owned());
                    if !f.is_dir() {
                        files.push(inside(&name, f.size(), f.encrypted()));
                    }
                }
                Ok(files)
            }
            Format::SevenZ => {
                let pw = password
                    .map_or_else(sevenz_rust2::Password::empty, sevenz_rust2::Password::new);
                let reader = sevenz_rust2::ArchiveReader::new_with_memory_limit(
                    BufReader::new(self.source()?),
                    pw,
                    DECODER_MEMORY_KB as usize,
                )
                .map_err(|e| seven_z_error(e, password.is_some()))?;
                let archive = reader.archive();
                few(archive.files.len())?;
                Ok((archive.files.iter().enumerate())
                    .filter(|(_, f)| !f.is_directory && !f.is_anti_item)
                    .map(|(i, f)| inside(&f.name, f.size, archive.is_file_encrypted(i)))
                    .collect())
            }
            Format::Rar => {
                let mut files = Vec::new();
                rar::each(self.first, password, |name, size, encrypted| {
                    files.push(inside(name, size, encrypted));
                    few(files.len())
                })?;
                Ok(files)
            }
            _ => Err(ExtractError::Unsupported("a tar has no list".into())),
        }
    }

    /// Extracts with one password (or none) into a work folder that becomes the result.
    fn attempt(&self, parent: &Path, password: Option<&str>) -> Res<Extracted> {
        let work = work_folder(parent, &self.detected.stem)?;
        let mut out = Out {
            root: work.clone(),
            budget: self.budget,
            free: self.free,
            written: 0,
            entries: 0,
            files: 0,
            skipped: 0,
        };
        let result = match self.detected.format {
            Format::Zip => self.zip(&mut out, password),
            Format::SevenZ => self.seven_z(&mut out, password),
            Format::Rar => rar::extract(self.first, &mut out, password),
            Format::Tar => untar(BufReader::new(self.source()?), &mut out),
            Format::TarGz => untar(
                flate2::read::MultiGzDecoder::new(BufReader::new(self.source()?)),
                &mut out,
            ),
            Format::TarXz => untar(
                lzma_rust2::XzReader::new_mem_limit(
                    BufReader::new(self.source()?),
                    true,
                    DECODER_MEMORY_KB,
                ),
                &mut out,
            ),
            Format::TarBz2 => untar(
                bzip2::read::MultiBzDecoder::new(BufReader::new(self.source()?)),
                &mut out,
            ),
            Format::TarZst => untar(ZstdFrames::new(BufReader::new(self.source()?)), &mut out),
        };
        let stem = &self.detected.stem;
        let inner = result
            .and_then(|()| out.anything())
            .map(|()| twice_named(&work, stem));
        let done = inner.and_then(|inner| {
            let folder = move_into_place(inner.as_ref().unwrap_or(&work), parent, stem)?;
            Ok((folder, inner.is_some()))
        });
        match done {
            Ok((folder, left)) => {
                if left {
                    remove_work_folder(&work);
                }
                Ok(Extracted {
                    folder,
                    files: out.files,
                    skipped: out.skipped,
                    parts: self.parts.to_vec(),
                })
            }
            Err(e) => {
                remove_work_folder(&work);
                Err(e)
            }
        }
    }

    fn zip(&self, out: &mut Out, password: Option<&str>) -> Res<()> {
        let mut zip = zip::ZipArchive::new(BufReader::new(self.source()?)).map_err(zip_error)?;
        let declared = (0..zip.len())
            .filter_map(|i| zip.by_index_raw(i).ok().map(|f| f.size()))
            .fold(0u64, u64::saturating_add);
        out.check_declared(declared, zip.len() as u64)?;
        for i in 0..zip.len() {
            out.entry()?;
            let entry = match password {
                Some(p) => zip.by_index_decrypt(i, p.as_bytes()),
                None => zip.by_index(i),
            };
            let mut entry = match entry {
                Ok(e) => e,
                Err(zip::result::ZipError::InvalidPassword) => {
                    return Err(ExtractError::WrongPassword);
                }
                Err(zip::result::ZipError::UnsupportedArchive(m))
                    if m == zip::result::ZipError::PASSWORD_REQUIRED =>
                {
                    return Err(ExtractError::WrongPassword);
                }
                Err(e) => return Err(zip_error(e)),
            };
            let name = entry
                .name()
                .map(|n| n.into_owned())
                .unwrap_or_else(|_| String::from_utf8_lossy(entry.name_raw()).into_owned());
            let rel = match safe_relative(&name) {
                Some(rel) if !entry.is_symlink() => rel,
                _ => {
                    out.skip(&name);
                    continue;
                }
            };
            if entry.is_dir() {
                out.dir(&rel)?;
                continue;
            }
            let exec = entry.unix_mode().is_some_and(|m| m & 0o111 != 0);
            let encrypted = entry.encrypted();
            match out.file(&rel, &mut entry, exec) {
                // A wrong ZipCrypto password passes its first check one time in 256: the
                // file's checksum at its end tells.
                Err(ExtractError::Damaged(_)) if encrypted => {
                    return Err(ExtractError::WrongPassword);
                }
                r => r?,
            }
        }
        Ok(())
    }

    fn seven_z(&self, out: &mut Out, password: Option<&str>) -> Res<()> {
        let pw = password.map_or_else(sevenz_rust2::Password::empty, sevenz_rust2::Password::new);
        let encrypted = password.is_some();
        let mut reader = sevenz_rust2::ArchiveReader::new_with_memory_limit(
            BufReader::new(self.source()?),
            pw,
            DECODER_MEMORY_KB as usize,
        )
        .map_err(|e| seven_z_error(e, encrypted))?;
        reader.set_thread_count(SEVEN_Z_THREADS);
        let files = &reader.archive().files;
        let declared = files.iter().map(|f| f.size).fold(0u64, u64::saturating_add);
        out.check_declared(declared, files.len() as u64)?;
        let mut stopped: Option<ExtractError> = None;
        let result = reader.for_each_entries(|entry, data| {
            let step = (|| -> Res<()> {
                if entry.is_anti_item {
                    return Ok(());
                }
                out.entry()?;
                let attrs = entry.windows_attributes;
                // Unix mode in the high bits (p7zip), or a Windows reparse point.
                let link = entry.has_windows_attributes
                    && ((attrs & 0x8000 != 0 && (attrs >> 16) & 0o170000 == 0o120000)
                        || attrs & 0x400 != 0);
                let Some(rel) = safe_relative(&entry.name).filter(|_| !link) else {
                    out.skip(&entry.name);
                    return Ok(());
                };
                if entry.is_directory {
                    return out.dir(&rel);
                }
                let exec = entry.has_windows_attributes
                    && attrs & 0x8000 != 0
                    && (attrs >> 16) & 0o111 != 0;
                out.file(&rel, data, exec)
            })();
            match step {
                Ok(()) => Ok(true),
                Err(e) => {
                    stopped = Some(e);
                    Err(sevenz_rust2::Error::Other("stopped".into()))
                }
            }
        });
        if let Some(e) = stopped {
            return Err(match e {
                ExtractError::Damaged(_) if encrypted => ExtractError::WrongPassword,
                e => e,
            });
        }
        result.map_err(|e| seven_z_error(e, encrypted))
    }
}

fn zip_error(e: zip::result::ZipError) -> ExtractError {
    use zip::result::ZipError;
    match e {
        ZipError::Io(e) => ExtractError::Io(e),
        ZipError::UnsupportedArchive(m) => ExtractError::Unsupported(m.to_string()),
        ZipError::InvalidPassword => ExtractError::WrongPassword,
        e => ExtractError::Damaged(e.to_string()),
    }
}

fn seven_z_error(e: sevenz_rust2::Error, encrypted: bool) -> ExtractError {
    use sevenz_rust2::Error as E;
    match e {
        E::PasswordRequired | E::MaybeBadPassword(_) => ExtractError::WrongPassword,
        E::ChecksumVerificationFailed | E::NextHeaderCrcMismatch if encrypted => {
            ExtractError::WrongPassword
        }
        E::UnsupportedCompressionMethod(m) => ExtractError::Unsupported(m),
        E::Unsupported(m) => ExtractError::Unsupported(m.into_owned()),
        E::MaxMemLimited { .. } => ExtractError::Unsupported("it needs too much memory".into()),
        E::Io(e, _) | E::FileOpen(e, _) => ExtractError::Io(e),
        e => ExtractError::Damaged(e.to_string()),
    }
}

fn untar(reader: impl Read, out: &mut Out) -> Res<()> {
    use tar::EntryType as T;
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|e| ExtractError::Damaged(e.to_string()))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| ExtractError::Damaged(e.to_string()))?;
        let kind = entry.header().entry_type();
        if matches!(
            kind,
            T::XGlobalHeader | T::XHeader | T::GNULongName | T::GNULongLink
        ) {
            continue;
        }
        out.entry()?;
        let name = entry
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(rel) = safe_relative(&name) else {
            out.skip(&name);
            continue;
        };
        match kind {
            T::Directory => out.dir(&rel)?,
            T::Regular | T::Continuous | T::GNUSparse => {
                let exec = entry.header().mode().is_ok_and(|m| m & 0o111 != 0);
                out.file(&rel, &mut entry, exec)?;
            }
            // Links, devices, pipes.
            _ => out.skip(&name),
        }
    }
    Ok(())
}

/// Where the files are written, with the limits.
struct Out {
    root: PathBuf,
    /// Bytes the archive may unpack to (see [`MAX_RATIO`]).
    budget: u64,
    free: Option<u64>,
    written: u64,
    entries: u64,
    files: u64,
    skipped: u64,
}

impl Out {
    /// Refuses before anything is written when the sizes the archive gives are too much.
    fn check_declared(&self, bytes: u64, entries: u64) -> Res<()> {
        if entries > MAX_ENTRIES {
            return Err(ExtractError::TooManyFiles);
        }
        if let Some(free) = self.free
            && bytes > free
        {
            return Err(ExtractError::NoSpace { need: bytes, free });
        }
        if bytes > self.budget {
            return Err(ExtractError::TooBig);
        }
        Ok(())
    }

    fn entry(&mut self) -> Res<()> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(ExtractError::TooManyFiles);
        }
        Ok(())
    }

    /// An archive nothing came out of isn't a success: it left an empty folder behind (#439).
    fn anything(&self) -> Res<()> {
        match (self.files, self.entries, self.skipped) {
            (0, 0, _) => Err(ExtractError::Damaged("there is nothing in it".into())),
            (0, _, n) if n > 0 => Err(ExtractError::Unsupported(
                "it has only links or files that belong outside its folder".into(),
            )),
            _ => Ok(()),
        }
    }

    fn skip(&mut self, name: &str) {
        // `./` (`tar czf x.tar.gz .` starts with it) is the folder itself: nothing is left out,
        // and the archive may be deleted after extracting (#439).
        if name.split(['/', '\\']).all(|p| matches!(p, "" | ".")) {
            return;
        }
        tracing::warn!("extract: skipped {name:?} (a link or a path outside the folder)");
        self.skipped += 1;
    }

    /// The bytes still allowed, and the error when they run out.
    fn room(&self) -> (u64, fn(u64, u64) -> ExtractError) {
        match self.free {
            Some(free) if free < self.budget => {
                (free, |need, free| ExtractError::NoSpace { need, free })
            }
            _ => (self.budget, |_, _| ExtractError::TooBig),
        }
    }

    /// Stops where the storage is full and may drop what doesn't fit without a word (a phone's).
    fn all_kept(&self) -> Res<()> {
        prism_engine::nothing_lost(&self.root).map_err(|_| ExtractError::NoSpace {
            need: self.written,
            free: 0,
        })
    }

    /// Creates the folders of `rel` that don't exist yet. False when something that isn't a
    /// folder is in the way. Of a path the system can't take none is made: hundreds of folders in
    /// each other are hard to get rid of again.
    fn parents(&mut self, rel: &Path) -> Res<bool> {
        if path_length(&self.root) + 1 + path_length(rel) >= MAX_PATH {
            return Err(ExtractError::LongPath);
        }
        let mut at = self.root.clone();
        for c in rel.components() {
            at.push(c);
            match fs::symlink_metadata(&at) {
                Ok(m) if m.is_dir() => {}
                Ok(_) => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&at) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && at.is_dir() => {}
                    Err(e) => return Err(e.into()),
                },
                Err(e) => return Err(e.into()),
            }
        }
        Ok(true)
    }

    fn dir(&mut self, rel: &Path) -> Res<()> {
        if !self.parents(rel)? {
            self.skip(&rel.display().to_string());
        }
        Ok(())
    }

    /// A free path for the file `rel` (its folders made): `rel`, or `name (2).ext`… when that's
    /// taken (two entries of one name, or names that differ only in case).
    fn reserve(&mut self, rel: &Path) -> Res<Option<(File, PathBuf)>> {
        if let Some(parent) = rel.parent()
            && !self.parents(parent)?
        {
            return Ok(None);
        }
        let first = self.root.join(rel);
        let name = rel
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for n in 1..10_000u32 {
            let path = if n == 1 {
                first.clone()
            } else {
                first.with_file_name(prism_engine::filename::numbered_name(&name, n))
            };
            match File::options().write(true).create_new(true).open(&path) {
                Ok(f) => return Ok(Some((f, path))),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(None)
    }

    fn file(&mut self, rel: &Path, data: &mut dyn Read, exec: bool) -> Res<()> {
        let Some((mut f, path)) = self.reserve(rel)? else {
            self.skip(&rel.display().to_string());
            return Ok(());
        };
        let (room, too_much) = self.room();
        let mut buf = vec![0u8; 256 * 1024];
        let mut looked_at = self.written;
        loop {
            let n = match data.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(read_error(e)),
            };
            self.written += n as u64;
            if self.written > room {
                return Err(too_much(self.written, room));
            }
            f.write_all(&buf[..n])?;
            // In a big file also on the way: others may make room again before its end.
            if self.written - looked_at >= 64 << 20 {
                looked_at = self.written;
                self.all_kept()?;
            }
        }
        f.flush()?;
        drop(f);
        self.all_kept()?;
        set_mode(&path, exec);
        self.files += 1;
        Ok(())
    }
}

/// The longest path the system takes, with the zero at its end.
const MAX_PATH: usize = if cfg!(windows) {
    32_767
} else if cfg!(target_vendor = "apple") {
    1024
} else {
    4096
};

/// The length of a path as the system counts it.
fn path_length(path: &Path) -> usize {
    if cfg!(windows) {
        path.to_string_lossy().encode_utf16().count()
    } else {
        path.as_os_str().len()
    }
}

/// A decoder's read error: bad data, or the disk.
fn read_error(e: io::Error) -> ExtractError {
    match e.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput | io::ErrorKind::UnexpectedEof => {
            ExtractError::Damaged(e.to_string())
        }
        _ if e.get_ref().is_some() => ExtractError::Damaged(e.to_string()),
        _ => ExtractError::Io(e),
    }
}

/// Unix: runnable or not, nothing more (no setuid, nobody else may write).
#[cfg(unix)]
fn set_mode(path: &Path, exec: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if exec { 0o755 } else { 0o644 };
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: bool) {}

/// An entry's path made safe to put under the folder: `\` and `/` both separate folders, `.`, a
/// root and a drive in front are dropped, and `..` makes it `None`. Each name is made valid on
/// every system (no `:` or `?`, no `CON`).
fn safe_relative(name: &str) -> Option<PathBuf> {
    let unified = name.replace('\\', "/");
    let mut out = PathBuf::new();
    for (i, part) in unified.split('/').enumerate() {
        match part {
            "" | "." => continue,
            ".." => return None,
            _ => {}
        }
        // "C:" at the start: a drive ("C:x" is made "C_x" below).
        if i == 0 && part.len() == 2 && part.as_bytes()[1] == b':' {
            continue;
        }
        let clean = prism_engine::filename::sanitize(part);
        let mut comps = Path::new(&clean).components();
        match (comps.next(), comps.next()) {
            (Some(Component::Normal(c)), None) => out.push(c),
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// A new hidden folder next to the archive to write into.
fn work_folder(parent: &Path, stem: &str) -> Res<PathBuf> {
    let mut tag = [0u8; 4];
    let _ = getrandom::fill(&mut tag);
    let short: String = stem.chars().take(40).collect();
    let dir = parent.join(format!(".{short}.prism-extract-{}", hex::encode(tag)));
    fs::create_dir(&dir)?;
    Ok(dir)
}

fn remove_work_folder(dir: &Path) {
    if let Err(e) = fs::remove_dir_all(dir) {
        // Windows: files an archive marked read-only.
        clear_read_only(dir);
        if fs::remove_dir_all(dir).is_err() {
            tracing::warn!("couldn't remove {}: {e}", dir.display());
        }
    }
}

#[cfg(windows)]
fn clear_read_only(dir: &Path) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(list) = fs::read_dir(&d) else { continue };
        for e in list.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(p),
                Ok(_) => {
                    if let Ok(m) = fs::metadata(&p) {
                        let mut perm = m.permissions();
                        #[allow(clippy::permissions_set_readonly_false)]
                        perm.set_readonly(false);
                        let _ = fs::set_permissions(&p, perm);
                    }
                }
                Err(_) => {}
            }
        }
    }
}

#[cfg(not(windows))]
fn clear_read_only(_: &Path) {}

/// `photos.zip` often has nothing but a folder `photos`. That one is the folder beside the archive then,
/// not a second one inside it. Also for `photos (2).zip`, which is the same archive once more.
fn twice_named(work: &Path, stem: &str) -> Option<PathBuf> {
    let mut list = fs::read_dir(work).ok()?;
    let (only, None) = (list.next()?.ok()?, list.next()) else {
        return None;
    };
    let name = only.file_name().to_string_lossy().to_lowercase();
    let stem = stem.to_lowercase();
    let first = (stem.strip_suffix(')'))
        .and_then(|s| s.rsplit_once('('))
        .filter(|(s, n)| !s.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map(|(s, _)| s.trim_end());
    let same = name == stem || first == Some(&name);
    (same && only.file_type().ok()?.is_dir()).then(|| only.path())
}

/// Renames the work folder to the archive's name. Windows: an antivirus may still be reading a
/// file that was just written (or Explorer shows the folder), which holds the folder. When that
/// takes too long, its contents are moved one by one; giving up here deleted the extracted files
/// and left an empty folder (#439).
fn move_into_place(work: &Path, parent: &Path, stem: &str) -> io::Result<PathBuf> {
    let mut last = None;
    for pause in MOVE_PAUSES {
        std::thread::sleep(std::time::Duration::from_millis(pause));
        let folder = free_folder(parent, stem);
        match fs::rename(work, &folder) {
            Ok(()) => return Ok(folder),
            Err(e) => last = Some(e),
        }
    }
    if let Some(e) = last {
        tracing::info!("extract: the folder is in use ({e}); moving the files one by one");
    }
    let folder = free_folder(parent, stem);
    fs::create_dir(&folder)?;
    if let Err(e) = move_contents(work, &folder) {
        remove_work_folder(&folder);
        return Err(e);
    }
    remove_work_folder(work);
    Ok(folder)
}

/// Waits before each try to rename the work folder, in ms.
const MOVE_PAUSES: [u64; 8] = [0, 50, 100, 200, 300, 400, 500, 800];

/// Moves what is in `from` into the folder `to`; a file another program holds is copied.
fn move_contents(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if fs::rename(&path, &target).is_ok() {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::create_dir(&target)?;
            move_contents(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
            prism_engine::nothing_lost(&target)?;
        }
    }
    Ok(())
}

/// `name`, or `name (2)`, `name (3)`… whichever doesn't exist yet.
fn free_folder(parent: &Path, name: &str) -> PathBuf {
    let first = parent.join(name);
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| parent.join(format!("{name} ({n})")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Files read one after another as one (the pieces of a cut archive).
struct Joined {
    files: Vec<(File, u64)>,
    len: u64,
    pos: u64,
}

impl Joined {
    fn open(parts: &[PathBuf]) -> Res<Self> {
        let mut files = Vec::with_capacity(parts.len());
        let mut len = 0u64;
        for p in parts {
            let f = File::open(p)?;
            let size = f.metadata()?.len();
            len = len.saturating_add(size);
            files.push((f, size));
        }
        Ok(Self { files, len, pos: 0 })
    }
}

impl Read for Joined {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut start = 0u64;
        for (f, size) in &mut self.files {
            if self.pos < start + *size {
                f.seek(SeekFrom::Start(self.pos - start))?;
                let want = buf.len().min((start + *size - self.pos) as usize);
                let n = f.read(&mut buf[..want])?;
                self.pos += n as u64;
                return Ok(n);
            }
            start += *size;
        }
        Ok(0)
    }
}

impl Seek for Joined {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = pos.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad seek"))?;
        Ok(self.pos)
    }
}

/// zstd frames one after another (`pzstd` and `zstd -T` write several).
struct ZstdFrames<R: BufRead> {
    src: R,
    dec: ruzstd::decoding::FrameDecoder,
    in_frame: bool,
}

impl<R: BufRead> ZstdFrames<R> {
    fn new(src: R) -> Self {
        let mut dec = ruzstd::decoding::FrameDecoder::new();
        dec.set_max_window_size(u64::from(DECODER_MEMORY_KB) * 1024);
        Self {
            src,
            dec,
            in_frame: false,
        }
    }
}

impl<R: BufRead> Read for ZstdFrames<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
        let bad = |e: FrameDecoderError| io::Error::new(io::ErrorKind::InvalidData, e.to_string());
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.in_frame {
                if self.src.fill_buf()?.is_empty() {
                    return Ok(0);
                }
                match self.dec.reset(&mut self.src) {
                    Ok(()) => self.in_frame = true,
                    Err(FrameDecoderError::ReadFrameHeaderError(
                        ReadFrameHeaderError::SkipFrame { length, .. },
                    )) => {
                        io::copy(
                            &mut (&mut self.src).take(u64::from(length)),
                            &mut io::sink(),
                        )?;
                        continue;
                    }
                    Err(e) => return Err(bad(e)),
                }
            }
            while self.dec.can_collect() == 0 && !self.dec.is_finished() {
                self.dec
                    .decode_blocks(
                        &mut self.src,
                        ruzstd::decoding::BlockDecodingStrategy::UptoBlocks(1),
                    )
                    .map_err(bad)?;
            }
            let n = self.dec.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            self.in_frame = false;
        }
    }
}

/// A build without the UnRAR library: a RAR stays as it is and the reason says why.
#[cfg(not(feature = "rar"))]
mod rar {
    use super::*;

    pub(super) fn each(
        _: &Path,
        _: Option<&str>,
        _: impl FnMut(&str, u64, bool) -> Res<()>,
    ) -> Res<()> {
        Err(ExtractError::NoRar)
    }

    pub(super) fn encrypted(_: &Path) -> Res<bool> {
        Err(ExtractError::NoRar)
    }

    pub(super) fn extract(_: &Path, _: &mut Out, _: Option<&str>) -> Res<()> {
        Err(ExtractError::NoRar)
    }
}

/// RAR through RARLAB's UnRAR library (the `unrar` crate).
#[cfg(feature = "rar")]
mod rar {
    use super::*;
    use unrar::error::{Code, UnrarError, When};

    // UnRAR's C++ calls advapi32 (CryptGenRandom, the registry), which the `unrar` crate doesn't
    // tell the linker: a program without another crate linking it failed to link.
    #[cfg(windows)]
    #[link(name = "advapi32")]
    unsafe extern "system" {}

    /// The library is used by one extraction at a time.
    static LOCK: parking_lot::Mutex<()> = parking_lot::const_mutex(());

    fn error(e: UnrarError, encrypted: bool) -> ExtractError {
        match (e.code, e.when) {
            (Code::MissingPassword | Code::BadPassword, _) => ExtractError::WrongPassword,
            (Code::BadData, When::Process) if encrypted => ExtractError::WrongPassword,
            // The next part is missing.
            (Code::EOpen, When::Read | When::Process) => ExtractError::MissingParts(Vec::new()),
            (Code::EOpen, _) => ExtractError::Io(io::Error::other(e.to_string())),
            (Code::NoMemory, _) => ExtractError::Unsupported("it needs too much memory".into()),
            (Code::ECreate | Code::EWrite | Code::EClose | Code::ERead, _) => {
                ExtractError::Io(io::Error::other(e.to_string()))
            }
            (Code::UnknownFormat, _) => ExtractError::Unsupported(e.to_string()),
            _ => ExtractError::Damaged(e.to_string()),
        }
    }

    fn open<'a>(first: &'a Path, pw: Option<&'a str>) -> unrar::Archive<'a> {
        match pw {
            Some(p) => unrar::Archive::with_password(first, p.as_bytes()),
            None => unrar::Archive::new(first),
        }
    }

    /// Tells `file` the name, the unpacked size and the encryption of each file in the list.
    pub(super) fn each(
        first: &Path,
        password: Option<&str>,
        mut file: impl FnMut(&str, u64, bool) -> Res<()>,
    ) -> Res<()> {
        // An archive just being extracted may take minutes.
        let Some(_one) = LOCK.try_lock_for(std::time::Duration::from_secs(5)) else {
            return Err(ExtractError::Io(io::ErrorKind::ResourceBusy.into()));
        };
        let encrypted = password.is_some();
        let list = open(first, password)
            .open_for_listing()
            .map_err(|e| error(e, encrypted))?;
        for header in list {
            let h = header.map_err(|e| error(e, encrypted))?;
            if !h.is_directory() {
                file(
                    &h.filename.to_string_lossy(),
                    h.unpacked_size,
                    h.is_encrypted(),
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn encrypted(first: &Path) -> Res<bool> {
        let _one = LOCK.lock();
        let list = match unrar::Archive::new(first).open_for_listing() {
            Ok(list) => list,
            Err(e) => {
                return match error(e, false) {
                    ExtractError::WrongPassword => Ok(true),
                    e => Err(e),
                };
            }
        };
        let mut any = false;
        for header in list {
            match header {
                Ok(h) => any |= h.is_encrypted(),
                Err(e) => {
                    return match error(e, false) {
                        ExtractError::WrongPassword => Ok(true),
                        e => Err(e),
                    };
                }
            }
        }
        Ok(any)
    }

    /// A link (a Unix one keeps its type in the mode; Windows ones are reparse points). 0x400 in a
    /// Unix mode (a file's or a folder's) is setgid, not a link.
    fn is_link(attr: u32) -> bool {
        match attr & 0xF000 {
            0xA000 => true,
            0x8000 | 0x4000 => false,
            _ => attr & 0x400 != 0,
        }
    }

    pub(super) fn extract(first: &Path, out: &mut Out, password: Option<&str>) -> Res<()> {
        let _one = LOCK.lock();
        let encrypted = password.is_some();
        // First the list (fast, nothing unpacked): sizes, and every part there.
        let mut declared = 0u64;
        let mut count = 0u64;
        let list = open(first, password)
            .open_for_listing()
            .map_err(|e| error(e, encrypted))?;
        for header in list {
            let h = header.map_err(|e| error(e, encrypted))?;
            declared = declared.saturating_add(h.unpacked_size);
            count += 1;
        }
        out.check_declared(declared, count)?;

        let mut archive = open(first, password)
            .open_for_processing()
            .map_err(|e| error(e, encrypted))?;
        loop {
            let Some(header) = archive.read_header().map_err(|e| error(e, encrypted))? else {
                break;
            };
            out.entry()?;
            let entry = header.entry();
            let name = entry.filename.to_string_lossy().into_owned();
            let rel = safe_relative(&name).filter(|_| !is_link(entry.file_attr));
            let target = match rel {
                Some(rel) if entry.is_directory() => {
                    out.dir(&rel)?;
                    None
                }
                Some(rel) => {
                    let (room, too_much) = out.room();
                    let need = out.written.saturating_add(entry.unpacked_size);
                    if need > room {
                        return Err(too_much(need, room));
                    }
                    match out.reserve(&rel)? {
                        Some((f, path)) => {
                            drop(f);
                            Some(path)
                        }
                        None => {
                            out.skip(&name);
                            None
                        }
                    }
                }
                None => {
                    out.skip(&name);
                    None
                }
            };
            archive = match &target {
                Some(path) => header.extract_to(path),
                None => header.skip(),
            }
            .map_err(|e| error(e, encrypted))?;
            if let Some(path) = target {
                written(out, &path)?;
            }
        }
        Ok(())
    }

    /// Counts a file the library wrote; a link it made anyway is removed.
    fn written(out: &mut Out, path: &Path) -> Res<()> {
        let meta = fs::symlink_metadata(path)?;
        #[cfg(unix)]
        let linked = {
            use std::os::unix::fs::MetadataExt;
            meta.nlink() > 1
        };
        #[cfg(not(unix))]
        let linked = false;
        if meta.file_type().is_symlink() || linked || !meta.is_file() {
            let _ = fs::remove_file(path).or_else(|_| fs::remove_dir(path));
            out.skip(&path.display().to_string());
            return Ok(());
        }
        out.written = out.written.saturating_add(meta.len());
        let (room, too_much) = out.room();
        if out.written > room {
            return Err(too_much(out.written, room));
        }
        out.all_kept()?;
        // The archive's attributes: no read-only (the work folder must stay removable), and
        // on Unix no setuid.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            set_mode(path, meta.permissions().mode() & 0o111 != 0);
        }
        #[cfg(windows)]
        if meta.permissions().readonly() {
            let mut perm = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = fs::set_permissions(path, perm);
        }
        out.files += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(path: &Path, files: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    fn tar_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        for (name, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_entry_type(tar::EntryType::Regular);
            // Written as given: the builder itself refuses `..`.
            let field = &mut h.as_old_mut().name;
            field[..name.len()].copy_from_slice(name.as_bytes());
            h.set_cksum();
            b.append(&h, *data).unwrap();
        }
        b.into_inner().unwrap()
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/rar")
            .join(name)
    }

    /// Copies fixtures into a new folder (extraction writes next to them).
    fn fixtures(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for n in names {
            fs::copy(fixture(n), dir.path().join(n)).unwrap();
        }
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn names_tell_the_format_and_the_part() {
        let d = |n: &str| detect(Path::new(n));
        assert_eq!(d("a.tar.gz").unwrap().format, Format::TarGz);
        assert_eq!(d("A.TGZ").unwrap().stem, "A");
        assert_eq!(d("x.tar.xz").unwrap().format, Format::TarXz);
        assert_eq!(d("x.txz").unwrap().format, Format::TarXz);
        assert_eq!(d("x.tar.bz2").unwrap().format, Format::TarBz2);
        assert_eq!(d("x.tbz2").unwrap().format, Format::TarBz2);
        assert_eq!(d("x.tar.zst").unwrap().format, Format::TarZst);
        assert_eq!(d("x.tar").unwrap().format, Format::Tar);
        assert_eq!(d("photos.zip").unwrap().stem, "photos");
        assert_eq!(d("photos.7z").unwrap().format, Format::SevenZ);
        assert_eq!(d("movie.mp4"), None);
        assert_eq!(d("notes.gz"), None);
        assert_eq!(d(".zip").unwrap().stem, "Extracted");
        // Split archives.
        let first = d("set.part1.rar").unwrap();
        assert_eq!(
            (first.format, first.part, first.stem.as_str()),
            (Format::Rar, Part::First, "set")
        );
        assert_eq!(
            d("dir/set.part03.rar").unwrap().part,
            Part::Later {
                first: Path::new("dir").join("set.part01.rar")
            }
        );
        assert_eq!(d("my.party.rar").unwrap().stem, "my.party");
        assert_eq!(
            d("old.r07").unwrap().part,
            Part::Later {
                first: PathBuf::from("old.rar")
            }
        );
        let seven = d("big.7z.001").unwrap();
        assert_eq!(
            (seven.format, seven.part, seven.stem.as_str()),
            (Format::SevenZ, Part::First, "big")
        );
        assert_eq!(
            d("big.7z.002").unwrap().part,
            Part::Later {
                first: PathBuf::from("big.7z.001")
            }
        );
        assert_eq!(d("big.zip.004").unwrap().format, Format::Zip);
        assert_eq!(d("movie.mkv.001"), None);
        assert!(is_archive_name("Setup.ZIP"));
        assert!(!is_archive_name("setup.exe"));
    }

    #[test]
    fn paths_stay_inside_the_folder() {
        assert_eq!(
            safe_relative("a/b.txt"),
            Some(PathBuf::from("a").join("b.txt"))
        );
        assert_eq!(
            safe_relative("a\\b.txt"),
            Some(PathBuf::from("a").join("b.txt"))
        );
        assert_eq!(safe_relative("./a//b"), Some(PathBuf::from("a").join("b")));
        assert_eq!(safe_relative("../etc/passwd"), None);
        assert_eq!(safe_relative("a/../../b"), None);
        assert_eq!(safe_relative("/../etc/passwd"), None);
        assert_eq!(safe_relative("C:\\..\\x.dll"), None);
        assert_eq!(safe_relative("C:"), None);
        assert_eq!(safe_relative("/"), None);
        assert_eq!(safe_relative(""), None);
        // A root or a drive in front is dropped: the file goes into the folder all the same.
        let inside = |a: &str, b: &str| Some(PathBuf::from(a).join(b));
        assert_eq!(safe_relative("/etc/passwd"), inside("etc", "passwd"));
        assert_eq!(safe_relative("\\\\server\\x"), inside("server", "x"));
        assert_eq!(
            safe_relative("C:\\Windows\\x.dll"),
            inside("Windows", "x.dll")
        );
        assert_eq!(safe_relative("C:/x.dll"), Some(PathBuf::from("x.dll")));
        // Names Windows can't have are made valid instead.
        assert_eq!(safe_relative("CON"), Some(PathBuf::from("_CON")));
        assert_eq!(safe_relative("a:b?.txt"), Some(PathBuf::from("a_b_.txt")));
    }

    #[test]
    fn a_zip_goes_into_a_new_folder_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("photos.zip");
        zip_with(&a, &[("a.txt", b"one"), ("sub/b.txt", b"two")]);
        let out = extract(&a, &[]).unwrap();
        assert_eq!(out.folder, dir.path().join("photos"));
        assert_eq!((out.files, out.skipped), (2, 0));
        assert_eq!(out.parts, vec![a.clone()]);
        assert_eq!(fs::read(out.folder.join("a.txt")).unwrap(), b"one");
        assert_eq!(
            fs::read(out.folder.join("sub").join("b.txt")).unwrap(),
            b"two"
        );
        // Again: a second folder, the first one untouched, no work folder left.
        let again = extract(&a, &[]).unwrap();
        assert_eq!(again.folder, dir.path().join("photos (2)"));
        assert_eq!(names(dir.path()), ["photos", "photos (2)", "photos.zip"]);
    }

    #[test]
    fn a_folder_called_like_its_archive_is_not_there_twice() {
        let dir = tempfile::tempdir().unwrap();
        let inside = |name: &str, files: &[(&str, &[u8])]| {
            let a = dir.path().join(name);
            zip_with(&a, files);
            let out = extract(&a, &[]).unwrap();
            (out.folder.clone(), names(&out.folder), out.files)
        };
        let folder = |name: &str| dir.path().join(name);
        let trip: &[(&str, &[u8])] = &[("Trip/a.txt", b"one"), ("Trip/sub/b.txt", b"two")];
        let flat = vec!["a.txt".to_string(), "sub".into()];
        assert_eq!(inside("trip.zip", trip), (folder("trip"), flat.clone(), 2));
        // Downloaded once more, and unpacked once more.
        assert_eq!(
            inside("trip (2).zip", trip),
            (folder("trip (2)"), flat.clone(), 2)
        );
        assert_eq!(inside("trip.zip", trip), (folder("trip (3)"), flat, 2));
        // Another name says something, and beside other files it stays where it was.
        assert_eq!(inside("download.zip", trip).1, ["Trip"]);
        let more: &[(&str, &[u8])] = &[("more/a.txt", b"one"), ("read me.txt", b"two")];
        assert_eq!(inside("more.zip", more).1, ["more", "read me.txt"]);
        // A file of that name is a file.
        assert_eq!(inside("lone.zip", &[("lone", b"x")]).1, ["lone"]);
        // Inside a folder of the same name only the first one is meant.
        assert_eq!(inside("in.zip", &[("in/in/a.txt", b"x")]).1, ["in"]);
        assert!(!names(dir.path()).iter().any(|n| n.starts_with('.')));
    }

    #[test]
    fn entries_outside_the_folder_are_skipped_and_counted() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("evil.zip");
        zip_with(
            &a,
            &[
                ("../outside.txt", b"x"),
                ("/abs.txt", b"x"),
                ("ok.txt", b"y"),
            ],
        );
        let out = extract(&a, &[]).unwrap();
        assert!(!dir.path().join("outside.txt").exists());
        assert!(out.folder.join("ok.txt").exists());
        assert!(out.folder.join("abs.txt").exists());
        assert_eq!((out.files, out.skipped), (2, 1));
    }

    /// #439: `tar czf x.tar.gz .` puts the folder itself (`./`) into the archive. It counted as left
    /// out, so "Delete the archive after extracting" kept the archive.
    #[test]
    fn the_folder_itself_is_not_an_entry_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("dot.tar");
        let mut w = tar::Builder::new(File::create(&a).unwrap());
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Directory);
        h.set_mode(0o755);
        h.set_size(0);
        w.append_data(&mut h, "./", io::empty()).unwrap();
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o644);
        h.set_size(3);
        w.append_data(&mut h, "./a.txt", &b"one"[..]).unwrap();
        w.finish().unwrap();
        drop(w);
        let out = extract(&a, &[]).unwrap();
        assert_eq!((out.files, out.skipped), (1, 0));
        assert_eq!(names(&out.folder), ["a.txt"]);
    }

    /// #439: an archive nothing came out of left an empty folder named after it.
    #[test]
    fn an_archive_without_files_to_extract_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty.zip");
        zip_with(&empty, &[]);
        assert!(matches!(
            extract(&empty, &[]),
            Err(ExtractError::Damaged(_))
        ));
        let outside = dir.path().join("outside.zip");
        zip_with(&outside, &[("../a.txt", b"x"), ("../../b.txt", b"x")]);
        assert!(matches!(
            extract(&outside, &[]),
            Err(ExtractError::Unsupported(_))
        ));
        assert_eq!(names(dir.path()), ["empty.zip", "outside.zip"]);
    }

    /// #439: another program (an antivirus, Explorer) keeps a file of the work folder open, so
    /// Windows doesn't let the folder be renamed. The files still end up in place.
    #[test]
    fn a_folder_in_use_is_moved_file_by_file() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join(".a.prism-extract-00");
        fs::create_dir_all(work.join("sub")).unwrap();
        fs::write(work.join("a.txt"), b"one").unwrap();
        fs::write(work.join("sub").join("b.txt"), b"two").unwrap();
        let mut open = File::options();
        open.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut open, 1);
        let held = open.open(work.join("sub").join("b.txt")).unwrap();
        let out = move_into_place(&work, dir.path(), "a").unwrap();
        assert_eq!(out, dir.path().join("a"));
        assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"one");
        assert_eq!(fs::read(out.join("sub").join("b.txt")).unwrap(), b"two");
        drop(held);
    }

    #[test]
    fn the_same_name_twice_keeps_both() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("twice.zip");
        let mut w = zip::ZipWriter::new(File::create(&a).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        w.start_file("a.txt", opts).unwrap();
        w.write_all(b"first").unwrap();
        // Same name in other case (one file on Windows and macOS), then a backslash path.
        w.start_file("A.TXT", opts).unwrap();
        w.write_all(b"second").unwrap();
        w.finish().unwrap();
        let out = extract(&a, &[]).unwrap();
        assert_eq!(out.files, 2);
        assert_eq!(fs::read(out.folder.join("a.txt")).unwrap(), b"first");
        assert_eq!(fs::read_dir(&out.folder).unwrap().count(), 2);
    }

    /// Folders in folders in folders: the system takes only so long a path.
    #[test]
    fn a_path_too_long_for_the_system_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("deep.zip");
        let deep = format!("{}a.txt", format!("{}/", "d".repeat(150)).repeat(250));
        zip_with(&archive, &[("first.txt", b"1"), (&deep, b"2")]);
        let e = extract(&archive, &[]).unwrap_err();
        assert_eq!(e.reason(), "longPath", "{e}");
        assert_eq!(names(dir.path()), ["deep.zip"], "nothing stays behind");
        // The same when only the system knows its limit.
        let e: ExtractError = io::Error::from(io::ErrorKind::InvalidFilename).into();
        assert_eq!(e.reason(), "longPath");
    }

    #[test]
    fn a_file_that_is_not_an_archive_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "fake.zip",
            "fake.7z",
            "fake.tar.gz",
            "fake.rar",
            "fake.tar.xz",
        ] {
            let a = dir.path().join(name);
            fs::write(&a, b"not an archive at all").unwrap();
            assert!(extract(&a, &[]).is_err(), "{name}");
        }
        assert_eq!(names(dir.path()).len(), 5, "{:?}", names(dir.path()));
        assert!(matches!(
            extract(&dir.path().join("x.mp4"), &[]),
            Err(ExtractError::NotAnArchive(_))
        ));
    }

    #[test]
    fn tar_in_every_packing() {
        let dir = tempfile::tempdir().unwrap();
        let tar = tar_with(&[("dir/hello.txt", b"hello"), ("top.txt", b"top")]);
        fs::write(dir.path().join("a.tar"), &tar).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&tar).unwrap();
        fs::write(dir.path().join("b.tgz"), gz.finish().unwrap()).unwrap();
        let mut xz =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        xz.write_all(&tar).unwrap();
        fs::write(dir.path().join("c.tar.xz"), xz.finish().unwrap()).unwrap();
        let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        bz.write_all(&tar).unwrap();
        fs::write(dir.path().join("d.tar.bz2"), bz.finish().unwrap()).unwrap();
        // Two zstd frames one after another.
        let half = tar.len() / 2;
        let mut zst = ruzstd::encoding::compress_to_vec(
            &tar[..half],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        zst.extend(ruzstd::encoding::compress_to_vec(
            &tar[half..],
            ruzstd::encoding::CompressionLevel::Fastest,
        ));
        fs::write(dir.path().join("e.tar.zst"), zst).unwrap();
        for (file, stem) in [
            ("a.tar", "a"),
            ("b.tgz", "b"),
            ("c.tar.xz", "c"),
            ("d.tar.bz2", "d"),
            ("e.tar.zst", "e"),
        ] {
            let out =
                extract(&dir.path().join(file), &[]).unwrap_or_else(|e| panic!("{file}: {e}"));
            assert_eq!(out.folder, dir.path().join(stem));
            assert_eq!(
                fs::read(out.folder.join("dir").join("hello.txt")).unwrap(),
                b"hello"
            );
            assert_eq!(fs::read(out.folder.join("top.txt")).unwrap(), b"top");
            assert_eq!((out.files, out.skipped), (2, 0), "{file}");
        }
    }

    #[test]
    fn tar_traversal_and_links_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        // A link to the parent folder, then a file "through" it.
        let mut b = tar::Builder::new(Vec::new());
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        link.set_mode(0o777);
        link.set_link_name("..").unwrap();
        link.set_cksum();
        b.append_data(&mut link, "up", io::empty()).unwrap();
        let mut tar = b.into_inner().unwrap();
        // Without its end marker, then entries written by hand.
        tar.truncate(tar.len() - 1024);
        tar.extend(tar_with(&[
            ("up/escaped.txt", b"x"),
            ("../evil.txt", b"x"),
            ("fine.txt", b"ok"),
        ]));
        let a = dir.path().join("links.tar");
        fs::write(&a, tar).unwrap();
        let out = extract(&a, &[]).unwrap();
        assert!(!dir.path().join("escaped.txt").exists());
        assert!(!dir.path().join("evil.txt").exists());
        assert_eq!(fs::read(out.folder.join("fine.txt")).unwrap(), b"ok");
        // The link and `..` are skipped; "up/escaped.txt" lands in a real folder "up".
        assert_eq!(out.skipped, 2);
        assert!(
            fs::symlink_metadata(out.folder.join("up"))
                .unwrap()
                .is_dir()
        );
    }

    #[test]
    fn seven_z_with_and_without_a_password() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("s.txt"), b"seven").unwrap();
        fs::write(src.join("sub").join("t.txt"), b"zip").unwrap();
        let plain = dir.path().join("plain.7z");
        sevenz_rust2::compress_to_path(&src, &plain).unwrap();
        let out = extract(&plain, &[]).unwrap();
        assert_eq!(fs::read(out.folder.join("s.txt")).unwrap(), b"seven");
        assert_eq!(
            fs::read(out.folder.join("sub").join("t.txt")).unwrap(),
            b"zip"
        );

        let locked = dir.path().join("locked.7z");
        sevenz_rust2::compress_to_path_encrypted(&src, &locked, "pass".into()).unwrap();
        assert!(matches!(
            extract(&locked, &[]),
            Err(ExtractError::NeedsPassword)
        ));
        assert!(matches!(
            extract(&locked, &["nope".into()]),
            Err(ExtractError::NeedsPassword)
        ));
        let out = extract(&locked, &["nope".into(), "pass".into()]).unwrap();
        assert_eq!(out.folder, dir.path().join("locked"));
        assert_eq!(fs::read(out.folder.join("s.txt")).unwrap(), b"seven");
        // Wrong tries leave no folders behind.
        assert_eq!(
            names(dir.path()),
            ["locked", "locked.7z", "plain", "plain.7z", "src"]
        );
    }

    #[test]
    fn what_is_inside_without_unpacking() {
        let dir = fixtures(&[
            "plain.rar",
            "secret.rar",
            "hidden.rar",
            "set.part1.rar",
            "set.part2.rar",
            "set.part3.rar",
        ]);
        let of = |n: &str, passwords: &[&str]| {
            let passwords: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
            let mut files = contents(&dir.path().join(n), &passwords)?;
            files.sort_by(|a, b| a.path.cmp(&b.path));
            Ok::<_, ExtractError>(files)
        };
        let file = |path: &str, size: u64, encrypted: bool| Inside {
            path: path.into(),
            size,
            encrypted,
        };
        let needs = |r: Res<Vec<Inside>>| matches!(r, Err(ExtractError::NeedsPassword));

        let plain = [file("a.txt", 3, false), file("sub/b.txt", 3, false)];
        if cfg!(feature = "rar") {
            assert_eq!(of("plain.rar", &[]).unwrap(), plain);
            // Only the files are encrypted, or their list too.
            assert_eq!(of("secret.rar", &[]).unwrap()[0], file("a.txt", 3, true));
            assert!(needs(of("hidden.rar", &[])) && needs(of("hidden.rar", &["nope"])));
            let hidden = of("hidden.rar", &["nope", "prism"]).unwrap();
            assert_eq!(hidden[0], file("a.txt", 3, true));
            // A later part leads to the whole set, where a file in several parts is one.
            let set = of("set.part1.rar", &[]).unwrap();
            assert_eq!(set[1], file("noise.bin", 9000, false));
            assert_eq!((set.len(), &set), (2, &of("set.part2.rar", &[]).unwrap()));
        }

        let src = dir.path().join("src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"one").unwrap();
        fs::write(src.join("sub").join("b.txt"), b"two").unwrap();
        sevenz_rust2::compress_to_path(&src, dir.path().join("p.7z")).unwrap();
        assert_eq!(of("p.7z", &[]).unwrap(), plain);
        let locked = dir.path().join("l.7z");
        sevenz_rust2::compress_to_path_encrypted(&src, &locked, "pass".into()).unwrap();
        assert!(needs(of("l.7z", &["nope"])));
        let named = [file("a.txt", 3, true), file("sub/b.txt", 3, true)];
        assert_eq!(of("l.7z", &["nope", "pass"]).unwrap(), named);

        let zip = dir.path().join("z.zip");
        zip_with(&zip, &[("sub/b.txt", b"two"), ("a.txt", b"one")]);
        assert_eq!(of("z.zip", &[]).unwrap(), plain);

        fs::write(dir.path().join("t.tar"), tar_with(&[("a.txt", b"one")])).unwrap();
        assert!(matches!(
            of("t.tar", &[]),
            Err(ExtractError::Unsupported(_))
        ));
        fs::write(dir.path().join("bad.7z"), b"not one").unwrap();
        assert!(of("bad.7z", &[]).is_err());
        // Nothing was unpacked.
        assert!(!dir.path().join("plain").exists() && !dir.path().join("p").exists());
    }

    #[test]
    fn a_seven_z_in_pieces_waits_for_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(&src).unwrap();
        // Random bytes don't compress: the archive is about as big as they are.
        let mut noise = vec![0u8; 20_000];
        getrandom::fill(&mut noise).unwrap();
        fs::write(src.join("noise.bin"), &noise).unwrap();
        let whole = dir.path().join("whole.7z");
        sevenz_rust2::compress_to_path(&src, &whole).unwrap();
        let bytes = fs::read(&whole).unwrap();
        let pieces: Vec<&[u8]> = bytes.chunks(8_000).collect();
        assert_eq!(pieces.len(), 3);
        for (i, p) in pieces.iter().enumerate().take(2) {
            fs::write(dir.path().join(format!("big.7z.{:03}", i + 1)), p).unwrap();
        }
        let first = dir.path().join("big.7z.001");
        match extract(&first, &[]) {
            Err(ExtractError::MissingParts(m)) => assert_eq!(m, ["big.7z.003"]),
            r => panic!("{r:?}"),
        }
        assert!(!dir.path().join("big").exists());
        fs::write(dir.path().join("big.7z.003"), pieces[2]).unwrap();
        // Any part leads to the set.
        let out = extract(&dir.path().join("big.7z.002"), &[]).unwrap();
        assert_eq!(out.folder, dir.path().join("big"));
        assert_eq!(fs::read(out.folder.join("noise.bin")).unwrap(), noise);
        assert_eq!(out.parts.len(), 3);
        delete_parts(&out.parts).unwrap();
        assert!(!first.exists());
    }

    #[test]
    fn a_zip_in_pieces() {
        let dir = tempfile::tempdir().unwrap();
        let whole = dir.path().join("whole.zip");
        let mut noise = vec![0u8; 30_000];
        getrandom::fill(&mut noise).unwrap();
        zip_with(&whole, &[("noise.bin", &noise)]);
        let bytes = fs::read(&whole).unwrap();
        let pieces: Vec<&[u8]> = bytes.chunks(12_000).collect();
        fs::write(dir.path().join("p.zip.001"), pieces[0]).unwrap();
        fs::write(dir.path().join("p.zip.002"), pieces[1]).unwrap();
        assert!(matches!(
            extract(&dir.path().join("p.zip.001"), &[]),
            Err(ExtractError::MissingParts(_))
        ));
        fs::write(dir.path().join("p.zip.003"), pieces[2]).unwrap();
        let out = extract(&dir.path().join("p.zip.001"), &[]).unwrap();
        assert_eq!(fs::read(out.folder.join("noise.bin")).unwrap(), noise);
    }

    #[test]
    fn zip_passwords_are_tried_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("secret.zip");
        let mut w = zip::ZipWriter::new(File::create(&a).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .with_aes_encryption(zip::AesMode::Aes256, "right");
        w.start_file("a.txt", opts).unwrap();
        w.write_all(b"hidden").unwrap();
        w.finish().unwrap();
        assert!(matches!(extract(&a, &[]), Err(ExtractError::NeedsPassword)));
        assert!(matches!(
            extract(&a, &["wrong".into(), "also wrong".into()]),
            Err(ExtractError::NeedsPassword)
        ));
        assert_eq!(names(dir.path()), ["secret.zip"]);
        let out = extract(&a, &["wrong".into(), "right".into()]).unwrap();
        assert_eq!(fs::read(out.folder.join("a.txt")).unwrap(), b"hidden");
    }

    /// Without the library a RAR says so, whatever its kind, and stays where it is.
    #[cfg(not(feature = "rar"))]
    #[test]
    fn a_rar_stays_when_it_cannot_be_unpacked() {
        let all = [
            "hidden.rar",
            "plain.rar",
            "secret.rar",
            "set.part1.rar",
            "set.part2.rar",
            "set.part3.rar",
        ];
        let dir = fixtures(&all);
        for name in all {
            let a = dir.path().join(name);
            for passwords in [&[][..], &["prism".to_string()]] {
                let e = extract(&a, passwords).unwrap_err();
                assert_eq!(e.reason(), "noRar", "{name}");
                let e = contents(&a, passwords).unwrap_err();
                assert_eq!(e.reason(), "noRar", "{name}");
            }
            assert_eq!(fs::read(&a).unwrap(), fs::read(fixture(name)).unwrap());
        }
        assert_eq!(names(dir.path()), all);
    }

    #[cfg(feature = "rar")]
    #[test]
    fn rar5_with_folders() {
        let dir = fixtures(&["plain.rar"]);
        let out = extract(&dir.path().join("plain.rar"), &[]).unwrap();
        assert_eq!(out.folder, dir.path().join("plain"));
        assert_eq!(fs::read(out.folder.join("a.txt")).unwrap(), b"one");
        assert_eq!(
            fs::read(out.folder.join("sub").join("b.txt")).unwrap(),
            b"two"
        );
        assert_eq!((out.files, out.skipped), (2, 0));
    }

    #[cfg(feature = "rar")]
    #[test]
    fn rar_passwords_for_files_and_for_the_list() {
        // secret.rar: the files are encrypted; hidden.rar: their names too. Password "prism".
        let dir = fixtures(&["secret.rar", "hidden.rar"]);
        for name in ["secret.rar", "hidden.rar"] {
            let a = dir.path().join(name);
            assert!(
                matches!(extract(&a, &[]), Err(ExtractError::NeedsPassword)),
                "{name}"
            );
            assert!(
                matches!(
                    extract(&a, &["nope".into()]),
                    Err(ExtractError::NeedsPassword)
                ),
                "{name}"
            );
            let out = extract(&a, &["nope".into(), "prism".into()]).unwrap();
            assert_eq!(
                fs::read(out.folder.join("a.txt")).unwrap(),
                b"one",
                "{name}"
            );
        }
        assert_eq!(
            names(dir.path()),
            ["hidden", "hidden.rar", "secret", "secret.rar"]
        );
    }

    #[cfg(feature = "rar")]
    #[test]
    fn a_rar_in_parts_needs_all_of_them() {
        use sha2::Digest;
        let dir = fixtures(&["set.part1.rar", "set.part2.rar"]);
        let first = dir.path().join("set.part1.rar");
        let r = extract(&first, &[]);
        assert!(matches!(r, Err(ExtractError::MissingParts(_))), "{r:?}");
        assert_eq!(names(dir.path()), ["set.part1.rar", "set.part2.rar"]);
        fs::copy(fixture("set.part3.rar"), dir.path().join("set.part3.rar")).unwrap();
        // A later part extracts the set from its first part.
        let out = extract(&dir.path().join("set.part3.rar"), &[]).unwrap();
        assert_eq!(out.folder, dir.path().join("set"));
        let noise = fs::read(out.folder.join("noise.bin")).unwrap();
        assert_eq!(
            hex::encode(sha2::Sha256::digest(&noise)),
            "2906f3df56311fb750e71d7b51a555204dd45a4285235f81cbf5b93bde9ff7ad"
        );
        assert_eq!(fs::read(out.folder.join("a.txt")).unwrap(), b"one");
        assert_eq!(out.parts.len(), 3);
    }

    /// A phone's full storage keeps only a part of what is unpacked, and says that it has it all.
    /// The archive may be deleted after a success, so this must not be one.
    #[test]
    fn nothing_is_extracted_onto_a_full_drive() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.zip");
        let mut w = zip::ZipWriter::new(File::create(&a).unwrap());
        w.start_file("big.bin", zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(&vec![7u8; 1 << 20]).unwrap();
        w.finish().unwrap();
        for n in ["set.part1.rar", "set.part2.rar", "set.part3.rar"] {
            fs::copy(fixture(n), dir.path().join(n)).unwrap();
        }
        let before = names(dir.path());
        prism_engine::pretend::full(dir.path(), true);
        for archive in ["a.zip", "set.part1.rar"] {
            if archive.ends_with(".rar") && !cfg!(feature = "rar") {
                continue;
            }
            let lost = extract(&dir.path().join(archive), &[]).unwrap_err();
            assert_eq!(lost.reason(), "noSpace", "{archive}: {lost}");
        }
        assert_eq!(names(dir.path()), before);
        prism_engine::pretend::full(dir.path(), false);
        let out = extract(&a, &[]).unwrap();
        assert_eq!(fs::read(out.folder.join("big.bin")).unwrap().len(), 1 << 20);
    }

    #[test]
    fn archives_that_unpack_to_too_much_are_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("bomb.tar.gz");
        // 64 MiB of zeros packs into ~64 KiB: with a budget of 1 MiB it is stopped.
        let mut tar = tar::Builder::new(Vec::new());
        let zeros = vec![0u8; 64 << 20];
        let mut h = tar::Header::new_gnu();
        h.set_size(zeros.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, "zeros.bin", &zeros[..]).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&tar.into_inner().unwrap()).unwrap();
        fs::write(&a, gz.finish().unwrap()).unwrap();
        let detected = detect(&a).unwrap();
        let parts = vec![a.clone()];
        let job = Job {
            first: &a,
            detected: &detected,
            parts: &parts,
            free: None,
            budget: 1 << 20,
        };
        assert!(matches!(
            job.attempt(dir.path(), None),
            Err(ExtractError::TooBig)
        ));
        // And no more than the disk has free.
        let job = Job {
            free: Some(1 << 20),
            budget: u64::MAX,
            ..job
        };
        assert!(matches!(
            job.attempt(dir.path(), None),
            Err(ExtractError::NoSpace { .. })
        ));
        assert_eq!(names(dir.path()), ["bomb.tar.gz"]);
    }

    #[test]
    fn deleting_the_parts() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.zip");
        fs::write(&a, b"x").unwrap();
        delete_parts(&[a.clone(), dir.path().join("gone.zip")]).unwrap();
        assert!(!a.exists());
    }
}
