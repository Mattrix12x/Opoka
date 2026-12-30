//! The operating system, as an interpreted program sees it. It works on every system that the compiler runs on.

use opoka_interp::{Host, Reply, Request, NOT_FOUND, NOT_PERMITTED};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Error, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct System {
    words: Vec<Vec<u8>>,
    /// The files that are open. The first one has the number 3.
    files: Vec<Option<File>>,
    /// What the program writes, if somebody wants to have it before anybody sees it.
    kept: Option<Vec<u8>>,
}

impl System {
    /// For a program that is started with these words.
    pub fn new(words: &[String]) -> System {
        System { words: std::iter::once("program").chain(words.iter().map(String::as_str)).map(|w| w.as_bytes().to_vec()).collect(), ..System::default() }
    }
    /// Keeps what the program writes instead of showing it.
    pub fn kept() -> System {
        System { kept: Some(Vec::new()), ..System::default() }
    }
    /// What the program has written.
    pub fn said(&self) -> String {
        String::from_utf8_lossy(self.kept.as_deref().unwrap_or_default()).into_owned()
    }
    fn file(&mut self, fd: i32) -> Option<&mut File> {
        self.files.get_mut(usize::try_from(fd).ok()?.checked_sub(3)?)?.as_mut()
    }
}

/// The number that C has for an error.
fn number(e: Error) -> u32 {
    match e.kind() {
        ErrorKind::NotFound => NOT_FOUND,
        ErrorKind::PermissionDenied => 13,
        ErrorKind::AlreadyExists => 17,
        ErrorKind::NotADirectory => 20,
        ErrorKind::IsADirectory => 21,
        ErrorKind::StorageFull => 28,
        ErrorKind::BrokenPipe => 32,
        ErrorKind::DirectoryNotEmpty => 39,
        _ => e.raw_os_error().filter(|_| cfg!(unix)).map_or(5, |n| n as u32),
    }
}

fn path(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// A moment as seconds since 1970 and the nanoseconds after them.
fn moment(t: SystemTime) -> (u64, u32) {
    t.duration_since(UNIX_EPOCH).map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()))
}

fn mode(m: &Metadata) -> u32 {
    #[cfg(unix)]
    return std::os::unix::fs::MetadataExt::mode(m);
    #[cfg(not(unix))]
    return if m.is_dir() { 0o040755 } else if m.is_symlink() { 0o120777 } else { 0o100644 };
}

impl Host for System {
    fn write(&mut self, fd: i32, bytes: &[u8]) -> i64 {
        if let (1 | 2, Some(kept)) = (fd, &mut self.kept) {
            kept.extend(bytes);
            return bytes.len() as i64;
        }
        let done = match fd {
            1 => std::io::stdout().write_all(bytes).and_then(|()| std::io::stdout().flush()),
            2 => std::io::stderr().write_all(bytes),
            _ => self.file(fd).map_or(Err(ErrorKind::InvalidInput.into()), |f| f.write_all(bytes)),
        };
        if done.is_ok() { bytes.len() as i64 } else { -1 }
    }
    fn read(&mut self, fd: i32, count: usize) -> Option<Vec<u8>> {
        let mut out = vec![0; count.min(1 << 20)];
        let n = if fd == 0 { std::io::stdin().read(&mut out).ok()? } else { self.file(fd)?.read(&mut out).ok()? };
        out.truncate(n);
        Some(out)
    }
    fn system(&mut self, r: Request) -> Result<Reply, u32> {
        let nothing = |r: std::io::Result<()>| r.map(|()| Reply::Number(0)).map_err(number);
        match r {
            Request::Open { path: p, flags } => {
                let has = |bit: u32| flags & bit != 0;
                let mut how = OpenOptions::new();
                how.read(flags & 3 != 1).write(flags & 3 != 0 && !has(0x400)).append(has(0x400)).truncate(has(0x200) && !has(0x400));
                how.create(has(0x40) && !has(0x80)).create_new(has(0x40) && has(0x80));
                let f = how.open(path(p)).map_err(number)?;
                // Reading a directory is what fails on Linux. Here, nothing can be read of one.
                if f.metadata().is_ok_and(|m| m.is_dir()) {
                    return Err(21);
                }
                let free = self.files.iter().position(Option::is_none).unwrap_or_else(|| {
                    self.files.push(None);
                    self.files.len() - 1
                });
                self.files[free] = Some(f);
                Ok(Reply::Number(free as u64 + 3))
            }
            Request::Close(fd) => {
                let place = usize::try_from(fd).ok().and_then(|n| n.checked_sub(3));
                match place.and_then(|n| self.files.get_mut(n)).and_then(Option::take) {
                    Some(_) => Ok(Reply::Number(0)),
                    None => Err(9),
                }
            }
            Request::Seek { fd, offset, from } => {
                let to = match from {
                    0 => SeekFrom::Start(offset as u64),
                    1 => SeekFrom::Current(offset),
                    _ => SeekFrom::End(offset),
                };
                self.file(fd).ok_or(9_u32)?.seek(to).map(Reply::Number).map_err(number)
            }
            Request::RemoveFile(p) => nothing(fs::remove_file(path(p))),
            Request::RemoveDirectory(p) => nothing(fs::remove_dir(path(p))),
            Request::MakeDirectory(p) => nothing(fs::create_dir(path(p))),
            Request::Rename { from, to } => nothing(fs::rename(path(from), path(to))),
            Request::Facts { path: p, follow } => {
                let m = if follow { fs::metadata(path(p)) } else { fs::symlink_metadata(path(p)) }.map_err(number)?;
                Ok(Reply::Facts { size: m.len(), mode: mode(&m), modified: m.modified().map_or((0, 0), moment) })
            }
            Request::Names(p) => {
                let names = fs::read_dir(path(p)).map_err(number)?.filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().into_owned().into_bytes()));
                Ok(Reply::List(names.collect()))
            }
            Request::Variable(name) => match std::env::var_os(String::from_utf8_lossy(name).as_ref()) {
                Some(v) => Ok(Reply::Bytes(v.to_string_lossy().into_owned().into_bytes())),
                None => Err(NOT_FOUND),
            },
            Request::CurrentDirectory => {
                let d = std::env::current_dir().map_err(number)?;
                let text = d.to_string_lossy().into_owned();
                Ok(Reply::Bytes(if cfg!(windows) { text.replace('\\', "/") } else { text }.into_bytes()))
            }
            Request::Arguments if !self.words.is_empty() => Ok(Reply::List(self.words.clone())),
            Request::Arguments => Err(NOT_PERMITTED),
            Request::Random(count) => {
                // Rust's library asks the system for the keys of its maps, and this makes bytes of them.
                let word = || RandomState::new().build_hasher().finish();
                Ok(Reply::Bytes(std::iter::repeat_with(word).flat_map(u64::to_le_bytes).take(count).collect()))
            }
            Request::Date => Ok(Reply::Facts { size: 0, mode: 0, modified: moment(SystemTime::now()) }),
        }
    }
}
