//! Folders private to the user: made with mode 0700, or tightened to it.

use std::fs::{self, DirBuilder, Metadata, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;

use thiserror::Error;

/// Whether the folders above the private one are made too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Parents {
    /// Make every missing folder above it, each with mode 0700.
    Make,
    /// The folder above it must exist already.
    Exist,
}

/// What a folder that is already there must be before its mode is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Existing {
    /// Any folder the path leads to, through symlinks.
    Followed,
    /// A folder itself, not a symlink, that user `uid` owns.
    OwnedBy(u32),
}

/// Why a private folder could not be set up.
#[derive(Debug, Error)]
pub(crate) enum PrivateDirError {
    /// The folder could not be made, read or tightened.
    #[error("{0}")]
    Io(#[from] io::Error),
    /// The path holds something other than the folder [`Existing`] asks
    /// for: no folder at all, or, for [`Existing::OwnedBy`], a symlink or a
    /// folder of another user.
    #[error("not the folder that was asked for")]
    NotOurs,
}

/// Make `dir` with mode 0700, or check that the one already there is what
/// `existing` asks for and set its mode to 0700.
pub(crate) fn private_dir(
    dir: &Path,
    parents: Parents,
    existing: Existing,
) -> Result<(), PrivateDirError> {
    let made = DirBuilder::new()
        .recursive(parents == Parents::Make)
        .mode(0o700)
        .create(dir);
    match made {
        // A recursive create already accepts a folder that is there, so
        // its "already exists" means something else is in the way.
        Err(err) if parents == Parents::Make || err.kind() != io::ErrorKind::AlreadyExists => {
            return Err(err.into());
        }
        _ => {}
    }
    let meta = examine(dir, existing)?;
    if meta.mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Make `dir` private as [`private_dir`] asks, as an `io::Error`:
/// a folder that is not the one asked for reads as not a directory.
pub(crate) fn make_private_dir(dir: &Path, parents: Parents, existing: Existing) -> io::Result<()> {
    private_dir(dir, parents, existing).map_err(|err| match err {
        PrivateDirError::Io(err) => err,
        PrivateDirError::NotOurs => io::ErrorKind::NotADirectory.into(),
    })
}

/// The metadata of `dir`, once it is what `existing` asks for.
fn examine(dir: &Path, existing: Existing) -> Result<Metadata, PrivateDirError> {
    let meta = match existing {
        Existing::Followed => fs::metadata(dir)?,
        Existing::OwnedBy(_) => fs::symlink_metadata(dir)?,
    };
    let owned = match existing {
        Existing::Followed => true,
        Existing::OwnedBy(uid) => meta.uid() == uid,
    };
    if meta.is_dir() && owned {
        Ok(meta)
    } else {
        Err(PrivateDirError::NotOurs)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use test_assert::{assert_matches, assert_ok, assert_that};
    use wmonad_test_support::fs::{make_dir, mode};

    use super::*;

    fn uid() -> u32 {
        rustix::process::getuid().as_raw()
    }

    /// An open folder under `root`, and a symlink to it named `name`.
    #[track_caller]
    fn linked(root: &Path, name: &str) -> (PathBuf, PathBuf) {
        let target = root.join("elsewhere");
        make_dir(&target, 0o755);
        let link = root.join(name);
        assert_ok!("the link to the folder", symlink(&target, &link));
        (target, link)
    }

    #[test]
    fn makes_the_folder_and_its_parents_private() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("state/wmonad/logs");
        private_dir(&dir, Parents::Make, Existing::Followed).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&root.path().join("state/wmonad")), 0o700);
    }

    #[test]
    fn needs_the_parent_unless_it_makes_parents() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("missing/wmonad");
        let result = private_dir(&dir, Parents::Exist, Existing::OwnedBy(uid()));
        assert_matches!(
            "the folder made under a missing parent",
            &result,
            Err(PrivateDirError::Io(err)) if err.kind() == io::ErrorKind::NotFound
        );
        // Positive control: an existing parent is enough.
        private_dir(
            &root.path().join("wmonad"),
            Parents::Exist,
            Existing::OwnedBy(uid()),
        )
        .unwrap();
    }

    #[test]
    fn tightens_a_loose_folder_either_way() {
        for existing in [Existing::Followed, Existing::OwnedBy(uid())] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join("wmonad");
            make_dir(&dir, 0o755);
            private_dir(&dir, Parents::Exist, existing).unwrap();
            assert_eq!(mode(&dir), 0o700, "{existing:?}");
        }
    }

    #[test]
    fn a_followed_symlink_is_accepted_and_its_folder_tightened() {
        let root = tempfile::tempdir().unwrap();
        let (target, link) = linked(root.path(), "logs");
        private_dir(&link, Parents::Make, Existing::Followed).unwrap();
        assert_eq!(mode(&target), 0o700);
    }

    #[test]
    fn an_owned_folder_refuses_a_symlink_and_leaves_its_target() {
        let root = tempfile::tempdir().unwrap();
        let (target, link) = linked(root.path(), "wmonad");
        let result = private_dir(&link, Parents::Exist, Existing::OwnedBy(uid()));
        assert_matches!(
            "the owned folder made over a link",
            result,
            Err(PrivateDirError::NotOurs)
        );
        assert_eq!(mode(&target), 0o755);
    }

    #[test]
    fn an_owned_folder_refuses_another_users_folder() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("wmonad");
        make_dir(&dir, 0o755);
        let result = private_dir(&dir, Parents::Exist, Existing::OwnedBy(uid() + 1));
        assert_matches!(
            "the owned folder made over another user's folder",
            result,
            Err(PrivateDirError::NotOurs)
        );
        assert_eq!(mode(&dir), 0o755);
    }

    #[test]
    fn a_dangling_symlink_is_refused_either_way() {
        let root = tempfile::tempdir().unwrap();
        let link = root.path().join("wmonad");
        symlink(root.path().join("gone"), &link).unwrap();
        let owned = private_dir(&link, Parents::Exist, Existing::OwnedBy(uid()));
        assert_matches!(
            "the owned folder made over a dangling link",
            owned,
            Err(PrivateDirError::NotOurs)
        );
        let made = private_dir(&link, Parents::Make, Existing::Followed);
        assert_matches!(
            "the followed folder made over a dangling link",
            &made,
            Err(PrivateDirError::Io(err)) if err.kind() == io::ErrorKind::AlreadyExists
        );
        // Nothing is made at the target.
        assert_that!(
            "the path of the dangling link's target",
            "a path that does not exist",
            &root.path().join("gone"),
            |path| !path.exists()
        );
    }

    #[test]
    fn a_file_in_the_way_is_refused_either_way() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("wmonad");
        fs::write(&file, "").unwrap();
        let owned = private_dir(&file, Parents::Exist, Existing::OwnedBy(uid()));
        assert_matches!(
            "the owned folder made over a file",
            owned,
            Err(PrivateDirError::NotOurs)
        );
        let made = private_dir(&file, Parents::Make, Existing::Followed);
        assert_matches!(
            "the followed folder made over a file",
            &made,
            Err(PrivateDirError::Io(err)) if err.kind() == io::ErrorKind::AlreadyExists
        );
        assert_ne!(mode(&file), 0o700, "the file is left as it was");
    }
}
