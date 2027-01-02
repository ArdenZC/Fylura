//! Bind current-user cleanup to the same bounded descriptor-relative tree
//! proof used for permanent removal. No later pass may adopt new children.
use super::{safe_trash_name, CleanupResult};
use crate::{
    fs_safety::{
        source_claim::{
            bound_tree::{Session, Snapshot},
            SourceClaimError,
        },
        VerifiedDirectory,
    },
    platform::macos::identity::MacPhysicalIdentity as Identity,
};
use std::{
    ffi::CString,
    fs, io,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

struct Captured {
    parent: VerifiedDirectory,
    identity: Identity,
    tree: Snapshot,
    session: Session,
}

pub(super) struct Plan {
    path: PathBuf,
    captured: Option<Captured>,
    preserved: usize,
}

const REFUSED: &str = "Fylura cleanup identity or ownership changed; object preserved";

impl Plan {
    pub(super) fn prepare_data_root(path: &Path) -> Result<Self, String> {
        Self::prepare_root(path, true, true)
            .map_err(|error| format!("Fylura database cleanup refused: {error}"))
    }

    pub(super) fn prepare(path: &Path, directory: bool) -> Result<Self, String> {
        Self::prepare_root(path, directory, false)
    }

    fn prepare_root(path: &Path, directory: bool, data_root: bool) -> Result<Self, String> {
        let mut plan = Self {
            path: path.to_owned(),
            captured: None,
            preserved: 0,
        };
        let expected = match Identity::from_path_no_follow(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(plan),
            other => other.map_err(|_| REFUSED)?,
        };
        let kind = if directory {
            libc::S_IFDIR
        } else {
            libc::S_IFREG
        };
        if expected.file_type != kind as u32 {
            return Err(REFUSED.into());
        }
        let parent =
            VerifiedDirectory::open_existing(path.parent().ok_or(REFUSED)?).map_err(|_| REFUSED)?;
        let tree = Snapshot::capture(
            &parent,
            path.file_name().ok_or(REFUSED)?,
            expected,
            None,
            |fd, name, id, depth| {
                if depth > 0 && safe_trash_name(name) {
                    plan.preserved += 1;
                    return Ok(false);
                }
                // Reject a directory in a reserved SQLite slot during the
                // bound inventory, before descending or clearing credentials.
                if data_root
                    && depth == 1
                    && id.file_type != libc::S_IFREG as u32
                    && super::database_entry_name(name)
                {
                    return Err(SourceClaimError::MacClaimIdentityMismatch);
                }
                let name = CString::new(name.as_bytes())
                    .map_err(|_| SourceClaimError::MacClaimPathUnreadable)?;
                let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
                if unsafe { libc::fstatat(fd, name.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) }
                    != 0
                    || stat.st_uid != unsafe { libc::geteuid() }
                    || stat.st_ino != id.ino
                    || stat.st_dev as u64 != id.dev
                    || stat.st_mode & libc::S_IWUSR == 0
                    || (id.file_type != libc::S_IFDIR as u32
                        && (id.file_type != libc::S_IFREG as u32 || id.nlink != 1))
                {
                    return Err(SourceClaimError::MacClaimIdentityMismatch);
                }
                Ok(true)
            },
        )
        .map_err(|e| format!("{REFUSED} ({e})"))?;
        // Establish private retirement before clearing any credentials.
        let session = Session::create(&parent).map_err(|e| format!("{REFUSED} ({e})"))?;
        plan.captured = Some(Captured {
            session,
            parent,
            identity: expected,
            tree,
        });
        Ok(plan)
    }

    pub(super) fn verify(&self) -> Result<(), String> {
        match &self.captured {
            Some(c) => c
                .session
                .verify()
                .and_then(|_| c.tree.check_unchanged(&c.parent))
                .map_err(|_| REFUSED.to_string()),
            None => require_absent(&self.path),
        }
    }

    pub(super) fn login_item(&self) -> Result<Option<plist::Value>, String> {
        let Some(c) = &self.captured else {
            self.verify()?;
            return Ok(None);
        };
        if c.identity.size > 1024 * 1024 {
            return Err(REFUSED.into());
        }
        self.verify()?;
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)
            .map_err(|_| REFUSED)?;
        if !c
            .identity
            .matches_strict(Identity::from_fd(&file).map_err(|_| REFUSED)?)
        {
            return Err(REFUSED.into());
        }
        let document = plist::Value::from_reader(&mut file).map_err(|_| REFUSED)?;
        self.verify()?;
        Ok(Some(document))
    }

    pub(super) fn finish(self) -> Result<CleanupResult, String> {
        self.verify()?;
        if let Some(c) = self.captured {
            c.tree
                .remove(&c.parent, &c.session, None, &mut || {})
                .map_err(|e| format!("cleanup incomplete ({e})"))?;
            if self.preserved == 0 {
                require_absent(&self.path)?;
            } else {
                if !c
                    .identity
                    .matches(Identity::from_path_no_follow(&self.path).map_err(|_| REFUSED)?)
                {
                    return Err(REFUSED.into());
                }
                super::verify_only_safe_trash_remains(&self.path)?;
            }
        }
        Ok(CleanupResult {
            preserved_safe_trash_roots: self.preserved,
        })
    }
}

fn require_absent(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(REFUSED.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_exchanged_root_child_leaf_and_links() {
        for name in ["data", "data/sub", "data/sub/leaf"] {
            let temp = super::super::tests::test_root("bound-uninstall");
            let root = temp.join("data");
            fs::create_dir_all(root.join("sub")).unwrap();
            let file = root.join("sub/leaf");
            fs::write(&file, b"old").unwrap();
            let plan = Plan::prepare(&root, true).unwrap();
            fs::rename(temp.join(name), temp.join("original")).unwrap();
            fs::create_dir_all(root.join("sub")).unwrap();
            fs::write(&file, b"new").unwrap();
            assert!(plan.finish().is_err());
            assert_eq!(fs::read(&file).unwrap(), b"new");
            std::os::unix::fs::symlink(&file, root.join("link")).unwrap();
            assert!(Plan::prepare(&root, true).is_err());
            fs::remove_dir_all(temp).unwrap();
        }
    }
}
