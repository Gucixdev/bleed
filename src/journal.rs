//! The journal: what was there before a change, kept so the change can be undone.
//! Nothing here deletes data. A file that is replaced is kept (hard link, or a copy when the link is not possible), a
//! file that is removed is moved in, and the only thing ever unlinked is a file or empty folder this very run created.
//! A change that cannot be undone is refused, not attempted.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

/// One thing to do on rollback.
#[derive(Clone, Debug, PartialEq)]
pub enum FsUndo {
    /// `path` was replaced; the old content is in `saved`.
    Restore { path: PathBuf, saved: PathBuf },
    /// `path` did not exist before.
    Created { path: PathBuf },
    /// `path` was moved to `saved`.
    Moved { path: PathBuf, saved: PathBuf },
    /// A folder this run made.
    MadeDir { path: PathBuf },
}

pub struct Journal {
    root: PathBuf,
    n: u32,
}

fn msg(path: &Path, what: &str, e: &io::Error) -> String {
    format!("{what} {}: {e}", path.display())
}

fn is_cross_device(e: &io::Error) -> bool {
    e.kind() == ErrorKind::CrossesDevices
}

impl Journal {
    /// The journal of one run lives in `base/.bleed/RUNID`, made when first needed.
    pub fn new(base: &Path) -> Journal {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Journal { root: base.join(".bleed").join(format!("{secs}-{}", std::process::id())), n: 0 }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn used(&self) -> bool {
        self.n > 0
    }

    fn slot(&mut self, path: &Path) -> Result<PathBuf, String> {
        fs::create_dir_all(&self.root).map_err(|e| msg(&self.root, "cannot make the journal folder", &e))?;
        self.n += 1;
        let name = path.file_name().map_or_else(|| "root".to_string(), |s| s.to_string_lossy().into_owned());
        Ok(self.root.join(format!("{}-{name}", self.n)))
    }

    /// Keep what is at `path` before it is changed. `in_place` says the file will be written where it stands (a
    /// redirect): then the old content is copied, because a hard link would share the bytes about to change. When
    /// the file is replaced by a rename instead (`fs.write`), a hard link is enough and costs nothing.
    pub fn snapshot(&mut self, path: &Path, in_place: bool) -> Result<FsUndo, String> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(FsUndo::Created { path: path.to_path_buf() }),
            Err(e) => Err(msg(path, "cannot look at", &e)),
            Ok(m) if m.is_dir() => Err(format!("{} is a folder, not a file", path.display())),
            Ok(m) if m.file_type().is_symlink() => Err(format!("{} is a symbolic link; not replaced in edition 1", path.display())),
            Ok(_) => {
                let saved = self.slot(path)?;
                let linked = if in_place { Err(io::Error::from(ErrorKind::Unsupported)) } else { fs::hard_link(path, &saved) };
                match linked {
                    Ok(()) => {}
                    Err(e) if is_cross_device(&e) || e.kind() == ErrorKind::Unsupported || e.kind() == ErrorKind::PermissionDenied => {
                        fs::copy(path, &saved).map_err(|e| msg(path, "cannot keep a copy of", &e))?;
                    }
                    Err(e) => return Err(msg(path, "cannot keep", &e)),
                }
                Ok(FsUndo::Restore { path: path.to_path_buf(), saved })
            }
        }
    }

    /// Move `path` into the journal (this is what `fs.remove` does).
    pub fn remove(&mut self, path: &Path) -> Result<FsUndo, String> {
        if let Err(e) = fs::symlink_metadata(path) {
            return Err(msg(path, "cannot remove", &e));
        }
        let saved = self.slot(path)?;
        match fs::rename(path, &saved) {
            Ok(()) => Ok(FsUndo::Moved { path: path.to_path_buf(), saved }),
            Err(e) if is_cross_device(&e) => {
                Err(format!("{} is on another filesystem than the journal; that cannot be undone, so it is refused", path.display()))
            }
            Err(e) => Err(msg(path, "cannot move", &e)),
        }
    }

    /// Make a folder. `None` when it is already there (nothing to undo).
    pub fn mkdir(&mut self, path: &Path) -> Result<Option<FsUndo>, String> {
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() => Ok(None),
            Ok(_) => Err(format!("{} exists and is not a folder", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                fs::create_dir(path).map_err(|e| msg(path, "cannot make the folder", &e))?;
                Ok(Some(FsUndo::MadeDir { path: path.to_path_buf() }))
            }
            Err(e) => Err(msg(path, "cannot look at", &e)),
        }
    }

    pub fn undo(&mut self, u: &FsUndo) -> Result<(), String> {
        match u {
            FsUndo::Restore { path, saved } => match fs::rename(saved, path) {
                Ok(()) => Ok(()),
                Err(e) if is_cross_device(&e) => {
                    let tmp = path.with_extension("bleed-restore");
                    fs::copy(saved, &tmp).map_err(|e| msg(path, "cannot restore", &e))?;
                    fs::rename(&tmp, path).map_err(|e| msg(path, "cannot restore", &e))
                }
                Err(e) => Err(msg(path, "cannot restore", &e)),
            },
            FsUndo::Moved { path, saved } => {
                if fs::symlink_metadata(path).is_ok() {
                    return Err(format!("{} exists again; the old one stays in {}", path.display(), saved.display()));
                }
                fs::rename(saved, path).map_err(|e| msg(path, "cannot move back", &e))
            }
            FsUndo::Created { path } => {
                if fs::symlink_metadata(path).is_err() {
                    return Ok(());
                }
                // A file this run made: keep its content in the journal, then take it away.
                let saved = self.slot(path)?;
                match fs::rename(path, &saved) {
                    Ok(()) => Ok(()),
                    Err(e) if is_cross_device(&e) => {
                        fs::copy(path, &saved).map_err(|e| msg(path, "cannot keep a copy of", &e))?;
                        fs::remove_file(path).map_err(|e| msg(path, "cannot take away", &e))
                    }
                    Err(e) => Err(msg(path, "cannot take away", &e)),
                }
            }
            FsUndo::MadeDir { path } => match fs::remove_dir(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                Err(e) => Err(msg(path, "cannot take away the folder", &e)),
            },
        }
    }
}

/// `path` made absolute and without `.` and `..`, without looking at the disk.
pub fn normalize(path: &Path, cwd: &Path) -> PathBuf {
    let full = if path.is_absolute() { path.to_path_buf() } else { cwd.join(path) };
    let mut out = PathBuf::new();
    for c in full.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// Like `normalize`, but the part that exists is resolved through symbolic links, so a link inside a scope that
/// points outside it does not get through.
pub fn resolve(path: &Path, cwd: &Path) -> PathBuf {
    let norm = normalize(path, cwd);
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut head = norm.clone();
    loop {
        if let Ok(real) = fs::canonicalize(&head) {
            let mut out = real;
            for t in tail.iter().rev() {
                out.push(t);
            }
            return out;
        }
        match (head.file_name().map(|s| s.to_owned()), head.parent().map(|p| p.to_path_buf())) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                head = parent;
            }
            _ => return norm,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A fresh folder under the system temp folder, removed by `Drop`.
    pub struct Tmp(pub PathBuf);
    impl Tmp {
        pub fn new(tag: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("bleed-test-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn snapshot_then_restore_gives_back_the_old_content() {
        let t = Tmp::new("snap");
        let f = t.0.join("a.txt");
        fs::write(&f, "old").unwrap();
        let mut j = Journal::new(&t.0);
        let u = j.snapshot(&f, false).unwrap();
        let tmp = t.0.join("a.tmp");
        fs::write(&tmp, "new").unwrap();
        fs::rename(&tmp, &f).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new");
        j.undo(&u).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "old");
    }

    #[test]
    fn in_place_snapshot_survives_a_write_to_the_same_file() {
        let t = Tmp::new("inplace");
        let f = t.0.join("a.txt");
        fs::write(&f, "old").unwrap();
        let mut j = Journal::new(&t.0);
        let u = j.snapshot(&f, true).unwrap();
        fs::write(&f, "new").unwrap(); // truncates the same inode
        j.undo(&u).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "old");
    }

    #[test]
    fn created_file_goes_into_the_journal_not_into_nothing() {
        let t = Tmp::new("created");
        let f = t.0.join("new.txt");
        let mut j = Journal::new(&t.0);
        let u = j.snapshot(&f, false).unwrap();
        assert!(matches!(u, FsUndo::Created { .. }));
        fs::write(&f, "made").unwrap();
        j.undo(&u).unwrap();
        assert!(!f.exists());
        let kept: Vec<_> = fs::read_dir(j.root()).unwrap().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(kept[0].as_ref().unwrap().path()).unwrap(), "made");
    }

    #[test]
    fn remove_moves_and_undo_moves_back() {
        let t = Tmp::new("remove");
        let f = t.0.join("keep.txt");
        fs::write(&f, "data").unwrap();
        let mut j = Journal::new(&t.0);
        let u = j.remove(&f).unwrap();
        assert!(!f.exists());
        j.undo(&u).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "data");
    }

    #[test]
    fn remove_of_a_folder_with_files_is_one_move() {
        let t = Tmp::new("rmdir");
        let d = t.0.join("d");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub/x"), "x").unwrap();
        let mut j = Journal::new(&t.0);
        let u = j.remove(&d).unwrap();
        assert!(!d.exists());
        j.undo(&u).unwrap();
        assert_eq!(fs::read_to_string(d.join("sub/x")).unwrap(), "x");
    }

    #[test]
    fn undo_of_a_move_refuses_to_overwrite() {
        let t = Tmp::new("again");
        let f = t.0.join("f");
        fs::write(&f, "1").unwrap();
        let mut j = Journal::new(&t.0);
        let u = j.remove(&f).unwrap();
        fs::write(&f, "2").unwrap();
        assert!(j.undo(&u).unwrap_err().contains("exists again"));
        assert_eq!(fs::read_to_string(&f).unwrap(), "2");
    }

    #[test]
    fn mkdir_and_its_undo() {
        let t = Tmp::new("mkdir");
        let d = t.0.join("d");
        let mut j = Journal::new(&t.0);
        assert!(j.mkdir(&d).unwrap().is_some());
        assert!(j.mkdir(&d).unwrap().is_none());
        j.undo(&FsUndo::MadeDir { path: d.clone() }).unwrap();
        assert!(!d.exists());
    }

    #[test]
    fn snapshot_refuses_folders_and_links() {
        let t = Tmp::new("refuse");
        let mut j = Journal::new(&t.0);
        assert!(j.snapshot(&t.0, false).unwrap_err().contains("folder"));
        let real = t.0.join("real");
        fs::write(&real, "x").unwrap();
        let link = t.0.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(j.snapshot(&link, false).unwrap_err().contains("symbolic link"));
    }

    #[test]
    fn normalize_and_resolve() {
        let cwd = Path::new("/a/b");
        assert_eq!(normalize(Path::new("./c/../d"), cwd), PathBuf::from("/a/b/d"));
        assert_eq!(normalize(Path::new("/x/../y"), cwd), PathBuf::from("/y"));
        let t = Tmp::new("resolve");
        let inside = t.0.join("in");
        let outside = t.0.join("out");
        fs::create_dir_all(&inside).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, inside.join("link")).unwrap();
        let r = resolve(&inside.join("link/new.txt"), &t.0);
        assert!(r.starts_with(fs::canonicalize(&outside).unwrap()), "{r:?}");
        assert!(!r.starts_with(fs::canonicalize(&inside).unwrap()));
    }
}
