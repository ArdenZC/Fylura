//! One private source per helper. A descriptor lock expires with its process.
//! The stage's own xattr binds its reservation to the physical objects created
//! before any source bytes are written. There is no independent recovery store.
use super::{
    stage_policy::{is_source_name, is_stage_name, stale, Object, StageBudget, MAX_STAGES},
    DEFAULT_MAX_ENTRIES, MAX_QUICK_LOOK_STAGE_BYTES, QUICK_LOOK_PENDING_CLEANUP_FAILED,
};
use crate::platform::macos::identity::MacPhysicalIdentity;
use std::{
    ffi::{CString, OsStr, OsString},
    fs::{File, TryLockError},
    io,
    os::{
        fd::{AsRawFd, FromRawFd, IntoRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
    path::{Path, PathBuf},
    time::SystemTime,
};

const TAG: &std::ffi::CStr = c"com.fylura.quick-look.stage.v1";
const MAX_TAG_BYTES: usize = 2048;
const MAX_SCAN: usize = DEFAULT_MAX_ENTRIES + MAX_STAGES * 2;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    stage: String,
    source: Vec<u8>,
    device: u64,
    cache_inode: u64,
    stage_inode: u64,
    source_inode: u64,
    output_inode: u64,
    reserved: u64,
}

fn require(valid: bool) -> io::Result<()> {
    if valid {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

fn object(file: &File) -> io::Result<Object> {
    let m = file.metadata()?;
    Ok(Object {
        device: m.dev(),
        inode: m.ino(),
        owner: m.uid(),
        mode: m.mode(),
        links: m.nlink(),
    })
}

fn verify(file: &File, device: u64, inode: u64, directory: bool) -> io::Result<()> {
    require(object(file)?.owned(unsafe { libc::geteuid() }, device, inode, directory))
}

pub(super) fn open_cache(path: &Path) -> io::Result<File> {
    require(
        path.is_absolute()
            && !path
                .components()
                .any(|c| c == std::path::Component::ParentDir),
    )?;
    let resolved =
        crate::fs_safety::path_guard::prepare_macos_path(path).map_err(io::Error::other)?;
    let cache = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY | libc::O_CLOEXEC)
        .open(resolved)?;
    require(cache.metadata()?.uid() == unsafe { libc::geteuid() })?;
    Ok(cache)
}

// All callers supply a generated component or an already validated single leaf.
fn child(parent: &File, name: &OsStr, directory: bool, create: bool) -> io::Result<File> {
    let name = CString::new(name.as_bytes())?;
    let parent = parent.as_raw_fd();
    let flags = libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
    let fd = if directory {
        if create && unsafe { libc::mkdirat(parent, name.as_ptr(), 0o700) } != 0 {
            return Err(io::Error::last_os_error());
        }
        unsafe {
            libc::openat(
                parent,
                name.as_ptr(),
                flags | libc::O_DIRECTORY | libc::O_RDONLY,
            )
        }
    } else if create {
        unsafe {
            libc::openat(
                parent,
                name.as_ptr(),
                flags | libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
                0o600 as libc::c_int,
            )
        }
    } else {
        unsafe { libc::openat(parent, name.as_ptr(), flags | libc::O_RDONLY) }
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn bound(parent: &File, name: &OsStr, file: &File) -> io::Result<()> {
    let expected = MacPhysicalIdentity::from_fd(file)?;
    require(expected.matches_strict(MacPhysicalIdentity::from_at(parent.as_raw_fd(), name)?))
}

fn unlink(parent: &File, name: &OsStr, file: &File, flags: i32) -> io::Result<()> {
    let component = CString::new(name.as_bytes())?;
    bound(parent, name, file)?;
    if unsafe { libc::unlinkat(parent.as_raw_fd(), component.as_ptr(), flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl Owner {
    fn save(&self, root: &File) -> io::Result<()> {
        let tag = serde_json::to_vec(self)?;
        require(tag.len() <= MAX_TAG_BYTES)?;
        if unsafe {
            libc::fsetxattr(
                root.as_raw_fd(),
                TAG.as_ptr(),
                tag.as_ptr().cast(),
                tag.len(),
                0,
                libc::XATTR_CREATE,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn load(cache: &File, root: &File, name: &str) -> io::Result<Self> {
        let mut tag = [0u8; MAX_TAG_BYTES];
        let len = unsafe {
            libc::fgetxattr(
                root.as_raw_fd(),
                TAG.as_ptr(),
                tag.as_mut_ptr().cast(),
                tag.len(),
                0,
                0,
            )
        };
        require(len > 0 && len <= MAX_TAG_BYTES as isize)?;
        let owner: Self = serde_json::from_slice(&tag[..len as usize])?;
        require(
            owner.stage == name
                && is_source_name(&owner.source)
                && owner.reserved <= MAX_QUICK_LOOK_STAGE_BYTES,
        )?;
        owner.verify_root(cache, root)?;
        Ok(owner)
    }

    fn verify_root(&self, cache: &File, root: &File) -> io::Result<()> {
        verify(cache, self.device, self.cache_inode, true)?;
        verify(root, self.device, self.stage_inode, true)?;
        bound(cache, OsStr::new(&self.stage), root)
    }

    fn verify_source(&self, root: &File, source: &File) -> io::Result<()> {
        verify(source, self.device, self.source_inode, false)?;
        require(source.metadata()?.len() <= self.reserved)?;
        bound(root, OsStr::from_bytes(&self.source), source)
    }

    // Only the recorded source is unlinkable. Unknown helper output, legacy
    // stages, replacement files and non-empty directories are never swept.
    fn remove(&self, cache: &File, root: &File, source: &File) -> io::Result<()> {
        self.verify_root(cache, root)?;
        self.verify_source(root, source)?;
        unlink(root, OsStr::from_bytes(&self.source), source, 0)?;
        let output = child(root, OsStr::new("output"), true, false)?;
        verify(&output, self.device, self.output_inode, true)?;
        unlink(root, OsStr::new("output"), &output, libc::AT_REMOVEDIR)?;
        unlink(cache, OsStr::new(&self.stage), root, libc::AT_REMOVEDIR)
    }
}

// Enumerate through the already verified cache handle, including when its
// original path has been renamed. Never enter an enumerated child by path.
fn directory_names(parent: &File, select: impl Fn(&OsStr) -> bool) -> io::Result<Vec<OsString>> {
    struct Stream(*mut libc::DIR);
    impl Drop for Stream {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let fd = parent.try_clone()?;
    let directory = unsafe { libc::fdopendir(fd.as_raw_fd()) };
    if directory.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _ = fd.into_raw_fd(); // fdopendir owns this duplicate until closedir.
    let stream = Stream(directory);
    let mut names = Vec::new();
    for _ in 0..MAX_SCAN {
        unsafe {
            *libc::__error() = 0;
        }
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(0) {
                Ok(names)
            } else {
                Err(error)
            };
        }
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        let name = OsStr::from_bytes(name.to_bytes());
        if name != "." && name != ".." && select(name) {
            names.push(name.to_owned());
        }
    }
    // Never admit more bytes based on an incomplete snapshot.
    Err(io::ErrorKind::InvalidData.into())
}

fn scan(cache: &File, now: SystemTime) -> io::Result<StageBudget> {
    let mut budget = StageBudget::default();
    for candidate in directory_names(cache, |name| name.to_str().is_some_and(is_stage_name))? {
        let Some(name) = candidate.to_str() else {
            continue;
        };
        let Ok(root) = child(cache, &candidate, true, false) else {
            continue;
        };
        let Ok(owner) = Owner::load(cache, &root, name) else {
            continue;
        };
        if root.try_lock().is_ok() {
            let name = OsStr::from_bytes(&owner.source);
            match MacPhysicalIdentity::from_at(root.as_raw_fd(), name) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Ok(id)
                    if id.dev == owner.device
                        && id.ino == owner.source_inode
                        && id.file_type == libc::S_IFREG as u32
                        && id.nlink == 1 =>
                {
                    if let Ok(source) = child(&root, name, false, false) {
                        let directory_time = root.metadata()?.modified()?;
                        let source_time = source.metadata()?.modified()?;
                        if stale(now, directory_time, source_time) {
                            if let Err(error) = owner.remove(cache, &root, &source) {
                                eprintln!("{QUICK_LOOK_PENDING_CLEANUP_FAILED}:{error}");
                            }
                            if source.metadata()?.nlink() == 0 {
                                continue;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        budget.retain(owner.reserved);
    }
    Ok(budget)
}

pub(super) fn cleanup_stale_pending_at(path: &Path, now: SystemTime) {
    let result = open_cache(path).and_then(|cache| {
        cache.try_lock()?;
        scan(&cache, now)
    });
    if let Err(error) = result {
        eprintln!("{QUICK_LOOK_PENDING_CLEANUP_FAILED}:{error}");
    }
}

pub(super) fn make_private(file: &File) -> io::Result<()> {
    let metadata = file.metadata()?;
    require(
        metadata.is_file() && metadata.uid() == unsafe { libc::geteuid() } && metadata.nlink() == 1,
    )?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
}

pub(super) struct Thumbnail {
    output: File,
    file: File,
    name: OsString,
    proof: MacPhysicalIdentity,
}

pub(super) struct Stage {
    cache_path: PathBuf,
    root: File,
    owner: Owner,
    pub(super) source: File,
}

impl Stage {
    pub(super) fn create(
        cache_path: &Path,
        name: &OsStr,
        reserved: u64,
        gated: bool,
    ) -> Result<Self, String> {
        Self::reserve(cache_path, name, reserved, gated)
            .map_err(|error| format!("macos_quick_look_stage_create_failed:{error}"))
    }

    fn reserve(cache_path: &Path, name: &OsStr, reserved: u64, gated: bool) -> io::Result<Self> {
        let cache = open_cache(cache_path)?;
        let cache_id = object(&cache)?;
        verify(&cache, cache_id.device, cache_id.inode, true)?;
        // Serialize the scan and reservation only. No lock on the cache is
        // held while copying bytes or waiting for qlmanage.
        let mut retries = 0;
        loop {
            match cache.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if retries < 10 => {
                    retries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Err(error) => return Err(error.into()),
            }
        }
        require(scan(&cache, SystemTime::now())?.admits(reserved))?;
        let mut filename = OsString::from("input");
        if let Some(extension) = Path::new(name).extension() {
            filename.push(".");
            filename.push(extension);
        }
        require(is_source_name(filename.as_bytes()))?;
        let prefix = if gated { ".gated-" } else { ".pending-" };
        let stage = format!("{prefix}{}", uuid::Uuid::new_v4());
        let root = child(&cache, OsStr::new(&stage), true, true)?;
        root.try_lock()?;
        let output = child(&root, OsStr::new("output"), true, true)?;
        let source = child(&root, &filename, false, true)?;
        let owner = Owner {
            device: cache_id.device,
            cache_inode: cache_id.inode,
            stage_inode: object(&root)?.inode,
            source_inode: object(&source)?.inode,
            output_inode: object(&output)?.inode,
            source: filename.as_bytes().to_vec(),
            stage,
            reserved,
        };
        let guard = Self {
            cache_path: cache_path.to_owned(),
            root,
            source,
            owner,
        };
        guard.verify(&cache)?;
        guard.owner.save(&guard.root)?;
        Ok(guard)
    }

    fn verify(&self, cache: &File) -> io::Result<()> {
        self.owner.verify_root(cache, &self.root)?;
        self.owner.verify_source(&self.root, &self.source)?;
        let output = child(&self.root, OsStr::new("output"), true, false)?;
        verify(&output, self.owner.device, self.owner.output_inode, true)
    }

    // Accept exactly one helper output. Resolve the leaf from the opened
    // output directory and retain that same descriptor through publication.
    pub(super) fn bind_thumbnail(&self, max_bytes: u64) -> io::Result<Thumbnail> {
        let cache = open_cache(&self.cache_path)?;
        self.verify(&cache)?;
        let output = child(&self.root, OsStr::new("output"), true, false)?;
        verify(&output, self.owner.device, self.owner.output_inode, true)?;
        let mut names = directory_names(&output, |_| true)?;
        require(names.len() == 1)?;
        let name = names.pop().ok_or(io::ErrorKind::NotFound)?;
        let mut expected = OsString::from(OsStr::from_bytes(&self.owner.source));
        expected.push(".png");
        require(name == expected || name == "thumbnail.png" || name == "input.png")?;
        let before = MacPhysicalIdentity::from_at(output.as_raw_fd(), &name)?;
        require(
            before.dev == self.owner.device
                && before.file_type == libc::S_IFREG as u32
                && before.nlink == 1
                && before.size > 0
                && before.size <= max_bytes,
        )?;
        let file = child(&output, &name, false, false)?;
        require(before.matches_strict(MacPhysicalIdentity::from_fd(&file)?))?;
        bound(&output, &name, &file)?;
        make_private(&file)?;
        verify(&file, self.owner.device, before.ino, false)?;
        let proof = MacPhysicalIdentity::from_fd(&file)?;
        require(proof.size == before.size && proof.mtime_ns == before.mtime_ns)?;
        bound(&output, &name, &file)?;
        Ok(Thumbnail {
            output,
            file,
            name,
            proof,
        })
    }

    pub(super) fn publish_thumbnail(
        &self,
        thumbnail: &Thumbnail,
        cache_name: &OsStr,
    ) -> io::Result<()> {
        require(
            Path::new(cache_name).file_name() == Some(cache_name)
                && cache_name.as_bytes().ends_with(b".png"),
        )?;
        let cache = open_cache(&self.cache_path)?;
        self.verify(&cache)?;
        let verify_output = || {
            verify(
                &thumbnail.output,
                self.owner.device,
                self.owner.output_inode,
                true,
            )?;
            bound(&self.root, OsStr::new("output"), &thumbnail.output)?;
            require(
                thumbnail
                    .proof
                    .matches_strict(MacPhysicalIdentity::from_fd(&thumbnail.file)?),
            )?;
            bound(&thumbnail.output, &thumbnail.name, &thumbnail.file)
        };
        verify_output()?;
        // fclonefileat consumes an open source descriptor and refuses an
        // occupied destination. Never fall back to renaming a mutable path.
        crate::platform::macos::copy::clone_file_if_possible(
            &thumbnail.file,
            cache.as_raw_fd(),
            cache_name,
        )
        .map_err(io::Error::other)?;
        let published = child(&cache, cache_name, false, false)?;
        let copy = MacPhysicalIdentity::from_fd(&published)?;
        verify(&published, self.owner.device, copy.ino, false)?;
        require(
            copy.ino != thumbnail.proof.ino
                && copy.size == thumbnail.proof.size
                && copy.mtime_ns == thumbnail.proof.mtime_ns,
        )?;
        verify_output()?;
        self.verify(&open_cache(&self.cache_path)?)?;
        bound(&cache, cache_name, &published)?;
        unlink(&thumbnail.output, &thumbnail.name, &thumbnail.file, 0)?;
        bound(&cache, cache_name, &published)
    }

    pub(super) fn verify_for_helper(&self) -> Result<(), String> {
        open_cache(&self.cache_path)
            .and_then(|cache| self.verify(&cache))
            .map_err(|_| super::QUICK_LOOK_SOURCE_IDENTITY_CHANGED.to_string())
    }

    pub(super) fn source_path(&self) -> PathBuf {
        self.cache_path
            .join(&self.owner.stage)
            .join(OsStr::from_bytes(&self.owner.source))
    }

    pub(super) fn output_path(&self) -> PathBuf {
        self.cache_path.join(&self.owner.stage).join("output")
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if let Err(error) = open_cache(&self.cache_path)
            .and_then(|cache| self.owner.remove(&cache, &self.root, &self.source))
        {
            eprintln!("{QUICK_LOOK_PENDING_CLEANUP_FAILED}:{error}");
        }
    }
}
