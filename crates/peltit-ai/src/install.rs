// SPDX-License-Identifier: Apache-2.0

//! Fetches what the user has chosen, checks it and puts it into a folder of
//! its own. A mark is written last, so what broke off never looks whole.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use peltit_update::ureq;
use sha2::{Digest, Sha256, Sha512};

use crate::Fault;
use crate::catalog::{self, Fetch, Hash, Item, Take};

const MARK: &str = "installed";
/// The most that one archive may unpack to.
const MOST: u64 = 1 << 30;
/// The same for a whole program.
const MOST_SEVEN: u64 = 24 << 30;

/// Hears how much is done; false stops the work.
pub type Heard<'a> = &'a mut dyn FnMut(u64) -> bool;

fn disk(e: io::Error) -> Fault {
    Fault::Disk(e.to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Base64, as the hashes of NuGet are written.
fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for part in bytes.chunks(3) {
        let all = part.iter().chain([0, 0].iter()).take(3);
        let all = all.fold(0u32, |sum, b| sum << 8 | u32::from(*b));
        for i in 0..4 {
            let sign = SIGNS[(all >> (18 - i * 6) & 63) as usize];
            out.push(if i > part.len() { '=' } else { sign.into() });
        }
    }
    out
}

fn is_whole(file: &Path, hash: Hash) -> io::Result<bool> {
    let mut file = File::open(file)?;
    Ok(match hash {
        Hash::Sha256(wanted) => {
            let mut sum = Sha256::new();
            copy(&mut file, |b| sum.update(b))?;
            hex(&sum.finalize()) == wanted
        }
        Hash::Sha512(wanted) => {
            let mut sum = Sha512::new();
            copy(&mut file, |b| sum.update(b))?;
            base64(&sum.finalize()) == wanted
        }
    })
}

fn copy(from: &mut impl Read, mut to: impl FnMut(&[u8])) -> io::Result<()> {
    let mut buffer = vec![0u8; 1 << 18];
    loop {
        match from.read(&mut buffer)? {
            0 => return Ok(()),
            n => to(&buffer[..n]),
        }
    }
}

/// Brings `fetch` into `part` and goes on where an earlier try broke off.
fn transfer(fetch: &Fetch, url: &str, part: &Path, heard: Heard<'_>) -> Result<(), Fault> {
    let network = |e: ureq::Error| Fault::Network(e.to_string());
    let mut have = fs::metadata(part).map_or(0, |m| m.len());
    if have > fetch.bytes {
        have = 0;
    }
    if !heard(have) {
        return Err(Fault::Cancelled);
    }
    if have == fetch.bytes {
        return Ok(());
    }
    let start = match fetch.take {
        Take::Piece { offset, .. } => offset,
        _ => 0,
    };
    let range = format!("bytes={}-{}", start + have, start + fetch.bytes - 1);
    // No end is set for the whole, only for a server that falls silent.
    let agent = peltit_update::agent(None);
    let request = agent.get(url).config();
    let request = request
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .build();
    // What is packed on the way has another length than the file.
    let request = request.header("Accept-Encoding", "identity");
    let answer = request.header("Range", range).call().map_err(network)?;
    let partial = answer.status().as_u16() == 206;
    let mut body = answer.into_body().into_reader();
    if !partial {
        // The server gives all of it: what comes before is passed over.
        let before = start + have;
        let passed = io::copy(&mut (&mut body).take(before), &mut io::sink());
        if passed.map_err(|e| Fault::Network(e.to_string()))? < before {
            return Err(Fault::Network("the file is too short".to_owned()));
        }
    }
    let mut file = OpenOptions::new();
    let file = file.create(true).write(true).truncate(have == 0);
    let mut file = file.append(false).open(part).map_err(disk)?;
    io::Seek::seek(&mut file, io::SeekFrom::Start(have)).map_err(disk)?;
    let mut buffer = vec![0u8; 1 << 17];
    while have < fetch.bytes {
        let most = buffer.len().min((fetch.bytes - have) as usize);
        let got = body.read(&mut buffer[..most]);
        let got = got.map_err(|e| Fault::Network(e.to_string()))?;
        if got == 0 {
            return Err(Fault::Network("the connection broke off".to_owned()));
        }
        file.write_all(&buffer[..got]).map_err(disk)?;
        have += got as u64;
        if !heard(have) {
            return Err(Fault::Cancelled);
        }
    }
    file.sync_all().map_err(disk)
}

/// Writes at most `room` bytes.
fn put(from: &mut dyn Read, to: &Path, room: &mut u64) -> Result<(), Fault> {
    let mut file = File::create(to).map_err(disk)?;
    let size = io::copy(&mut from.take(*room + 1), &mut file).map_err(disk)?;
    if size > *room {
        return Err(Fault::Damaged);
    }
    *room -= size;
    file.sync_all().map_err(disk)
}

/// Takes all out of a `.7z`. `go_on` is asked between the pieces.
fn unpack_seven(part: &Path, folder: &Path, go_on: &mut dyn FnMut() -> bool) -> Result<(), Fault> {
    use sevenz_rust2::ExtractLimits;
    // The library has its own kind of errors; what really happened is here.
    let mut fault = None;
    let limits = ExtractLimits::new().max_total_size(MOST_SEVEN);
    let open = File::open(part).map(BufReader::new).map_err(disk)?;
    let mut buffer = vec![0u8; 1 << 18];
    let done = sevenz_rust2::decompress_with_extract_fn_and_limits(
        open,
        folder,
        limits,
        |entry, data, to| {
            if entry.is_directory() {
                fs::create_dir_all(to)?;
                return Ok(true);
            }
            if let Some(above) = to.parent() {
                fs::create_dir_all(above)?;
            }
            let mut file = File::create(to)?;
            loop {
                if !go_on() {
                    fault = Some(Fault::Cancelled);
                    return Err(std::io::Error::other("cancelled").into());
                }
                match data.read(&mut buffer)? {
                    0 => return Ok(true),
                    n => {
                        if let Err(e) = file.write_all(&buffer[..n]) {
                            fault = Some(disk(e));
                            return Err(std::io::Error::other("the disk").into());
                        }
                    }
                }
            }
        },
    );
    done.map_err(|_| fault.unwrap_or(Fault::Damaged))
}

fn unpack(
    fetch: &Fetch,
    part: &Path,
    folder: &Path,
    go_on: &mut dyn FnMut() -> bool,
) -> Result<(), Fault> {
    let mut room = MOST;
    let open = || File::open(part).map(BufReader::new).map_err(disk);
    match fetch.take {
        Take::File(name) => fs::rename(part, folder.join(name)).map_err(disk)?,
        Take::Piece { name, size, .. } => {
            let to = folder.join(name);
            room = size;
            put(
                &mut flate2::read::DeflateDecoder::new(open()?),
                &to,
                &mut room,
            )?;
            if !is_whole(&to, fetch.hash).map_err(disk)? {
                let _ = fs::remove_file(to);
                let _ = fs::remove_file(part);
                return Err(Fault::Damaged);
            }
        }
        Take::Seven => unpack_seven(part, folder, go_on)?,
        Take::Zip(files) => {
            let mut zip = zip::ZipArchive::new(open()?).map_err(|_| Fault::Damaged)?;
            for (inside, name) in files {
                let mut file = zip.by_name(inside).map_err(|_| Fault::Damaged)?;
                put(&mut file, &folder.join(name), &mut room)?;
            }
        }
        Take::Tar(begins, not) => {
            let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(open()?));
            for entry in tar.entries().map_err(disk)? {
                let mut entry = entry.map_err(disk)?;
                let path = entry.path().map_err(disk)?.into_owned();
                let inner = path.parent().is_some_and(|p| p.ends_with("lib"));
                let name = path.file_name().and_then(|n| n.to_str());
                let Some(name) = name.filter(|n| {
                    let wanted = begins.iter().any(|b| n.starts_with(b));
                    inner && wanted && !not.iter().any(|w| n.contains(w))
                }) else {
                    continue;
                };
                let to = folder.join(name);
                if entry.header().entry_type().is_file() {
                    put(&mut entry, &to, &mut room)?;
                } else if entry.header().entry_type().is_symlink() {
                    let link = entry.link_name().map_err(disk)?;
                    link_to(link.as_deref(), &to)?;
                }
            }
        }
    }
    let _ = fs::remove_file(part);
    Ok(())
}

/// Libraries have several names; a link may only name a file beside it.
#[cfg(unix)]
fn link_to(link: Option<&Path>, to: &Path) -> Result<(), Fault> {
    let link = link.ok_or(Fault::Damaged)?;
    if link.file_name() != Some(link.as_os_str()) {
        return Err(Fault::Damaged);
    }
    let _ = fs::remove_file(to);
    std::os::unix::fs::symlink(link, to).map_err(disk)
}

#[cfg(not(unix))]
fn link_to(_: Option<&Path>, _: &Path) -> Result<(), Fault> {
    Ok(())
}

/// The folders with everything that was downloaded. Copies are of one.
#[derive(Clone, Debug)]
pub struct Store {
    /// Of PeltIt.
    root: PathBuf,
    /// The one that the user has chosen for what is downloaded from now on.
    chosen: Arc<RwLock<Option<PathBuf>>>,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            chosen: Arc::default(),
        }
    }

    /// The folder of PeltIt, whatever the user has chosen.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Downloads go to `folder`. What is elsewhere is used from there.
    pub fn choose(&self, folder: Option<PathBuf>) {
        *self.chosen.write().unwrap_or_else(PoisonError::into_inner) = folder;
    }

    /// All folders, the one for downloads first.
    pub fn roots(&self) -> Vec<PathBuf> {
        let chosen = self.chosen.read().unwrap_or_else(PoisonError::into_inner);
        let own = Some(&self.root).filter(|r| chosen.as_ref() != Some(*r));
        chosen.iter().chain(own).cloned().collect()
    }

    fn folder_in(root: &Path, item: &Item) -> PathBuf {
        root.join(item.shared().unwrap_or(item.id))
    }

    /// The main file of an item in one of the folders, if it is whole.
    fn whole_in(root: &Path, item: &Item) -> Option<PathBuf> {
        let folder = Self::folder_in(root, item);
        let file = folder.join(item.main);
        let whole = if item.shared().is_some() {
            // Others may have put it there: its size tells.
            fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() == item.bytes())
        } else {
            let mark = fs::read_to_string(folder.join(MARK)).unwrap_or_default();
            mark == item.version && file.is_file()
        };
        whole.then_some(file)
    }

    /// Where an item is, or where it comes to.
    pub fn folder(&self, item: &Item) -> PathBuf {
        let roots = self.roots();
        let there = roots.iter().find(|r| Self::whole_in(r, item).is_some());
        let root = there.or(roots.first()).unwrap_or(&self.root);
        Self::folder_in(root, item)
    }

    /// The note that a file among those of others was downloaded here.
    fn note(folder: &Path, item: &Item) -> PathBuf {
        folder.join(format!("{}.peltit", item.main))
    }

    /// Whether it may be taken away: files of others may not.
    pub fn is_own(&self, item: &Item) -> bool {
        item.shared().is_none() || Self::note(&self.folder(item), item).is_file()
    }

    /// The main file of what is installed, in the version of the catalogue.
    pub fn file(&self, id: &'static str) -> Result<PathBuf, Fault> {
        let missing = Fault::Missing(id);
        let item = catalog::find(id).ok_or(missing.clone())?;
        let mut roots = self.roots().into_iter();
        roots.find_map(|r| Self::whole_in(&r, item)).ok_or(missing)
    }

    pub fn has(&self, id: &'static str) -> bool {
        self.file(id).is_ok()
    }

    /// The item with what it needs, without what is there.
    pub fn lacks(&self, item: &'static Item) -> Vec<&'static Item> {
        let needs = item.needs.and_then(catalog::find);
        let all = needs.into_iter().chain([item]);
        all.filter(|i| !self.has(i.id)).collect()
    }

    /// How much is transferred for an item and what it needs.
    pub fn bytes(&self, item: &'static Item) -> u64 {
        self.lacks(item).iter().map(|i| i.bytes()).sum()
    }

    /// How much of the disk is needed for an item and what it needs, and how
    /// much there is.
    pub fn room(&self, item: &'static Item) -> (u64, Option<u64>) {
        let needed = self.lacks(item).iter().map(|i| i.room()).sum();
        // The folder itself may not be there yet.
        let root = self.roots().into_iter().next().unwrap_or_default();
        let mut above = root.ancestors();
        let there = above.find(|f| f.is_dir());
        (needed, there.and_then(|f| fs4::available_space(f).ok()))
    }

    pub fn install(&self, item: &'static Item, heard: Heard<'_>) -> Result<(), Fault> {
        let (needed, free) = self.room(item);
        if let Some(free) = free.filter(|f| *f < needed) {
            return Err(Fault::Room(needed, free));
        }
        let mut before = 0;
        for item in self.lacks(item) {
            if !item.is_offered() {
                return Err(Fault::Missing(item.id));
            }
            self.one(item, item.files, &mut |have| heard(before + have))?;
            before += item.bytes();
        }
        Ok(())
    }

    fn one(&self, item: &Item, files: &[Fetch], heard: Heard<'_>) -> Result<(), Fault> {
        let folder = self.folder(item);
        fs::create_dir_all(&folder).map_err(disk)?;
        let shared = item.shared().is_some();
        if shared {
            let file = folder.join(item.main);
            if file.exists() {
                let why = format!("another file is there: {}", file.display());
                return Err(Fault::Disk(why));
            }
        } else {
            let _ = fs::remove_file(folder.join(MARK));
        }
        let mut before = 0;
        for (i, fetch) in files.iter().enumerate() {
            let part = if shared {
                format!("{}.part", item.main)
            } else {
                format!("{}-{i}.part", item.version)
            };
            let part = folder.join(part);
            transfer(fetch, fetch.url, &part, &mut |have| heard(before + have))?;
            let own = matches!(fetch.take, Take::Piece { .. });
            if !own && !is_whole(&part, fetch.hash).map_err(disk)? {
                let _ = fs::remove_file(&part);
                return Err(Fault::Damaged);
            }
            before += fetch.bytes;
            unpack(fetch, &part, &folder, &mut || heard(before))?;
        }
        if !folder.join(item.main).is_file() {
            return Err(Fault::Damaged);
        }
        let mark = if shared {
            Self::note(&folder, item)
        } else {
            folder.join(MARK)
        };
        fs::write(mark, item.version).map_err(disk)
    }

    /// Takes away what was downloaded here, and nothing of the user.
    pub fn remove(&self, item: &Item) -> Result<(), Fault> {
        let folder = self.folder(item);
        let done = if item.shared().is_none() {
            fs::remove_dir_all(folder)
        } else if self.is_own(item) {
            let file = fs::remove_file(folder.join(item.main));
            file.and_then(|()| fs::remove_file(Self::note(&folder, item)))
        } else {
            Ok(())
        };
        match done {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(disk(e)),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::{BufRead, Cursor};
    use std::net::TcpListener;

    use super::*;

    /// Answers `times` requests with `bytes`, or the part that is asked
    /// for; the first answer breaks off after `cut` bytes.
    fn serve(bytes: Vec<u8>, times: usize, cut: usize, ranges: bool) -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for i in 0..times {
                let (mut stream, _) = server.accept().unwrap();
                let mut from = 0;
                let mut to = bytes.len();
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let line = line.unwrap().to_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(range) = line.strip_prefix("range: bytes=").filter(|_| ranges) {
                        let (a, b) = range.split_once('-').unwrap();
                        from = a.parse().unwrap();
                        to = b.parse::<usize>().unwrap() + 1;
                    }
                }
                let status = if ranges {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                let body = &bytes[from..to];
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                let end = if i == 0 {
                    cut.min(body.len())
                } else {
                    body.len()
                };
                stream.write_all(&body[..end]).unwrap();
            }
        });
        address
    }

    fn sha256(bytes: &[u8]) -> &'static str {
        Box::leak(hex(&Sha256::digest(bytes)).into_boxed_str())
    }

    fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let how = zip::write::SimpleFileOptions::default();
        for (name, bytes) in files {
            zip.start_file(*name, how).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn item(main: &'static str) -> Item {
        Item {
            id: "test",
            version: "1",
            main,
            files: &[],
            needs: None,
            ..Item {
                id: "",
                kind: catalog::Kind::Runtime,
                name: "",
                version: "",
                license: "",
                source: "",
                files: &[],
                main: "",
                needs: None,
            }
        }
    }

    fn fetch(url: String, bytes: usize, hash: &'static str, take: Take) -> Fetch {
        Fetch {
            url: Box::leak(url.into_boxed_str()),
            bytes: bytes as u64,
            hash: Hash::Sha256(hash),
            take,
        }
    }

    #[test]
    fn a_broken_download_goes_on_where_it_stopped() {
        let bytes: Vec<u8> = (0..300_000u32).map(|x| (x * 7) as u8).collect();
        for ranges in [true, false] {
            let home = tempfile::tempdir().unwrap();
            let store = Store::new(home.path().to_owned());
            let url = serve(bytes.clone(), 2, 200_000, ranges);
            let all = [fetch(url, bytes.len(), sha256(&bytes), Take::File("model"))];
            let item = item("model");
            let first = store.one(&item, &all, &mut |_| true);
            assert!(matches!(first, Err(Fault::Network(_))), "{first:?}");
            assert!(!store.folder(&item).join(MARK).exists());
            let mut heard = Vec::new();
            let second = store.one(&item, &all, &mut |have| {
                heard.push(have);
                true
            });
            second.unwrap();
            assert_eq!(heard[0], 200_000, "what was there is used");
            assert_eq!(*heard.last().unwrap(), 300_000);
            let file = store.folder(&item).join("model");
            assert_eq!(fs::read(file).unwrap(), bytes);
        }
    }

    #[test]
    fn another_file_than_the_catalogue_names_is_thrown_away() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(home.path().to_owned());
        let url = serve(b"evil".to_vec(), 1, 4, true);
        let all = [fetch(url, 4, sha256(b"good"), Take::File("model"))];
        let item = item("model");
        let done = store.one(&item, &all, &mut |_| true);
        assert_eq!(done, Err(Fault::Damaged));
        assert_eq!(fs::read_dir(store.folder(&item)).unwrap().count(), 0);
        store.remove(&item).unwrap();
        store.remove(&item).unwrap();
        assert!(!store.folder(&item).exists());
    }

    #[test]
    fn one_file_of_a_large_archive_is_fetched_alone() {
        let own = b"a library ".repeat(5000);
        let zip = zipped(&[("other", &[9; 5000]), ("lib/own", &own), ("last", b"x")]);
        let (offset, packed) = {
            let mut read = zip::ZipArchive::new(Cursor::new(&zip)).unwrap();
            let file = read.by_name("lib/own").unwrap();
            (file.data_start().unwrap(), file.compressed_size())
        };
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(home.path().to_owned());
        let url = serve(zip, 1, usize::MAX, true);
        let take = Take::Piece {
            offset,
            name: "own",
            size: own.len() as u64,
        };
        let all = [fetch(url, packed as usize, sha256(&own), take)];
        let item = item("own");
        store.one(&item, &all, &mut |_| true).unwrap();
        assert_eq!(fs::read(store.folder(&item).join("own")).unwrap(), own);
        let left = fs::read_dir(store.folder(&item)).unwrap().count();
        assert_eq!(left, 2, "the file and the mark");
    }

    #[test]
    fn only_the_libraries_leave_a_tar() {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for name in [
            "oidn/lib/libtbb.so.12",
            "oidn/lib/libOpenImageDenoise.so.2",
            "oidn/lib/libOpenImageDenoise_device_hip.so",
            "oidn/bin/oidnTest",
            "oidn/lib/cmake/libtbb.cmake",
        ] {
            let mut head = tar::Header::new_gnu();
            head.set_size(3);
            head.set_mode(0o644);
            tar.append_data(&mut head, name, &b"abc"[..]).unwrap();
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(home.path().to_owned());
        let url = serve(bytes.clone(), 1, usize::MAX, true);
        let take = Take::Tar(&["libOpenImageDenoise", "libtbb"], &["_hip"]);
        let all = [fetch(url, bytes.len(), sha256(&bytes), take)];
        let item = item("libtbb.so.12");
        store.one(&item, &all, &mut |_| true).unwrap();
        let names = fs::read_dir(store.folder(&item)).unwrap();
        let mut names: Vec<_> = names.map(|n| n.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, [MARK, "libOpenImageDenoise.so.2", "libtbb.so.12"]);
    }

    #[test]
    fn files_in_a_shared_folder_are_those_of_others() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(home.path().join("own"));
        let other = home.path().join("chosen");
        store.choose(Some(other.clone()));
        let item = catalog::find(catalog::SD15).unwrap();
        let file = other.join("checkpoints").join(item.main);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        // Another file by this name is not written over.
        fs::write(&file, b"mine").unwrap();
        assert!(!store.has(item.id));
        let done = store.one(item, item.files, &mut |_| true);
        assert!(matches!(done, Err(Fault::Disk(_))));
        // The right one is used, and stays when it is to be removed.
        File::create(&file).unwrap().set_len(item.bytes()).unwrap();
        assert_eq!(store.file(item.id), Ok(file.clone()));
        assert!(!store.is_own(item));
        store.remove(item).unwrap();
        assert!(file.exists());
        fs::write(Store::note(file.parent().unwrap(), item), "").unwrap();
        store.remove(item).unwrap();
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 0);
    }

    #[test]
    fn what_was_there_is_used_after_another_folder_is_chosen() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(home.path().join("own"));
        let item = catalog::find(catalog::FAST).unwrap();
        let folder = store.folder(item);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(item.main), "").unwrap();
        fs::write(folder.join(MARK), item.version).unwrap();
        let copy = store.clone();
        store.choose(Some(home.path().join("chosen")));
        assert!(copy.has(item.id));
        assert_eq!(copy.folder(item), folder);
        let oidn = catalog::find(catalog::OIDN).unwrap();
        assert!(copy.folder(oidn).starts_with(home.path().join("chosen")));
    }

    #[test]
    fn a_program_comes_out_of_a_7z_and_may_be_stopped() {
        let home = tempfile::tempdir().unwrap();
        let from = home.path().join("from");
        fs::create_dir_all(from.join("app/inner")).unwrap();
        fs::write(from.join("app/main.py"), b"run").unwrap();
        fs::write(from.join("app/inner/data"), vec![7; 700_000]).unwrap();
        let file = home.path().join("a.7z");
        sevenz_rust2::compress_to_path(&from, &file).unwrap();
        let bytes = fs::read(file).unwrap();
        let store = Store::new(home.path().join("to"));
        let item = item("app/main.py");
        for stop in [true, false] {
            let url = serve(bytes.clone(), 1, usize::MAX, true);
            let all = [fetch(url, bytes.len(), sha256(&bytes), Take::Seven)];
            let mut whole = 0;
            let done = store.one(&item, &all, &mut |have| {
                whole += u32::from(have == bytes.len() as u64);
                !stop || whole < 4
            });
            assert_eq!(done, if stop { Err(Fault::Cancelled) } else { Ok(()) });
            assert_eq!(store.folder(&item).join(MARK).exists(), !stop);
        }
        let data = fs::read(store.folder(&item).join("app/inner/data")).unwrap();
        assert_eq!(data, vec![7; 700_000]);
    }

    #[test]
    fn hashes_are_written_as_their_sources_do() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(hex(&[0, 255]), "00ff");
    }

    #[test]
    fn the_catalogue_is_sound() {
        for item in &catalog::ITEMS {
            assert!(item.needs.is_none_or(|n| catalog::find(n).is_some()));
            for file in item.files {
                assert!(file.url.starts_with("https://") && file.bytes > 0);
                let length = match file.hash {
                    Hash::Sha256(text) => (text.len(), 64),
                    Hash::Sha512(text) => (text.len(), 88),
                };
                assert_eq!(length.0, length.1, "{}", item.id);
            }
        }
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(home.path().to_owned());
        assert!(!store.has(catalog::FAST));
        let fast = catalog::find(catalog::FAST).unwrap();
        let lacks: Vec<_> = store.lacks(fast).iter().map(|i| i.id).collect();
        assert_eq!(lacks, [catalog::RUNTIME, catalog::FAST]);
    }
}
