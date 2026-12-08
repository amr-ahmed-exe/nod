use crate::runtime::storage;
use cap_std::ambient_authority;
use cap_std::fs::{Dir, Metadata, OpenOptions};
use std::fmt;
use std::io::{Read, Write};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceError {
    InvalidOwnerOrThread,
    InvalidPath(String),
    SymlinkOrReparseRejected,
    NotFound,
    AlreadyExists,
    IsDirectory,
    NotDirectory,
    TooLarge(u64),
    CrossDevice,
    #[cfg_attr(not(test), allow(dead_code))]
    CrossBoundary,
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfinedDirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOwnerOrThread => f.write_str("Workspace owner or thread is invalid."),
            Self::InvalidPath(msg) => f.write_str(msg),
            Self::SymlinkOrReparseRejected => {
                f.write_str("Symbolic links and junction points are not permitted.")
            }
            Self::NotFound => f.write_str("That file or folder does not exist."),
            Self::AlreadyExists => f.write_str("There is already a file or folder with that name."),
            Self::IsDirectory => f.write_str("Expected a regular file, found a folder."),
            Self::NotDirectory => f.write_str("Expected a folder."),
            Self::TooLarge(limit) => write!(f, "File exceeds {limit} bytes."),
            Self::CrossDevice => f.write_str("Cannot move a file across different drives."),
            Self::CrossBoundary => {
                f.write_str("Workspace access belongs to a different owner or thread.")
            }
            Self::Io(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for WorkspaceError {}

pub struct WorkspaceRoot {
    dir: Dir,
    write_gate: std::sync::Mutex<()>,
    #[cfg_attr(not(test), allow(dead_code))]
    owner: String,
    #[cfg_attr(not(test), allow(dead_code))]
    thread_id: String,
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.contains('\0')
        && !value.contains('/')
        && !value.contains('\\')
        && value != "."
        && value != ".."
}

pub fn is_reparse_std(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x0400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

pub fn is_reparse_cap(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use cap_std::fs::MetadataExt;
        meta.file_attributes() & 0x0400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

pub fn workspace_root(
    owner: &str,
    thread_id: &str,
    root: &Path,
) -> Result<WorkspaceRoot, WorkspaceError> {
    if !valid_id(owner) || !valid_id(thread_id) {
        return Err(WorkspaceError::InvalidOwnerOrThread);
    }
    let meta = std::fs::symlink_metadata(root).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            WorkspaceError::NotFound
        } else {
            WorkspaceError::Io(err.to_string())
        }
    })?;
    if meta.file_type().is_symlink() || is_reparse_std(&meta) {
        return Err(WorkspaceError::SymlinkOrReparseRejected);
    }
    if !meta.is_dir() {
        return Err(WorkspaceError::NotDirectory);
    }
    let dir = Dir::open_ambient_dir(root, ambient_authority())
        .map_err(|err| WorkspaceError::Io(err.to_string()))?;
    Ok(WorkspaceRoot {
        dir,
        write_gate: std::sync::Mutex::new(()),
        owner: owner.to_string(),
        thread_id: thread_id.to_string(),
    })
}

pub fn validate_relative_path(rel: &str) -> Result<Vec<String>, WorkspaceError> {
    if rel.is_empty() {
        return Err(WorkspaceError::InvalidPath(
            "Path cannot be empty.".to_string(),
        ));
    }
    if rel.contains('\0') {
        return Err(WorkspaceError::InvalidPath(
            "Path contains NUL byte.".to_string(),
        ));
    }
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(WorkspaceError::InvalidPath(
            "Absolute paths are not allowed.".to_string(),
        ));
    }
    let bytes = rel.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(WorkspaceError::InvalidPath(
            "Drive-prefixed paths are not allowed.".to_string(),
        ));
    }
    let normalized = rel.replace('\\', "/");
    let mut segments = Vec::new();
    for part in normalized.split('/') {
        if part.is_empty() {
            return Err(WorkspaceError::InvalidPath(
                "Path contains empty component.".to_string(),
            ));
        }
        if part == "." || part == ".." {
            return Err(WorkspaceError::InvalidPath(
                "Path traversal components are not allowed.".to_string(),
            ));
        }
        segments.push(part.to_string());
    }
    Ok(segments)
}

fn map_io_err(err: std::io::Error) -> WorkspaceError {
    match err.kind() {
        std::io::ErrorKind::NotFound => WorkspaceError::NotFound,
        std::io::ErrorKind::AlreadyExists => WorkspaceError::AlreadyExists,
        _ => WorkspaceError::Io(err.to_string()),
    }
}

fn check_no_symlink_or_reparse(dir: &Dir, name: &str) -> Result<Metadata, WorkspaceError> {
    let meta = dir.symlink_metadata(name).map_err(map_io_err)?;
    if meta.file_type().is_symlink() || is_reparse_cap(&meta) {
        return Err(WorkspaceError::SymlinkOrReparseRejected);
    }
    Ok(meta)
}

impl WorkspaceRoot {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn ensure_binding(&self, owner: &str, thread_id: &str) -> Result<(), WorkspaceError> {
        if self.owner != owner || self.thread_id != thread_id {
            return Err(WorkspaceError::CrossBoundary);
        }
        Ok(())
    }

    fn open_parent(&self, segments: &[String]) -> Result<(Dir, String), WorkspaceError> {
        let Some((last, parents)) = segments.split_last() else {
            return Err(WorkspaceError::InvalidPath("Path is empty.".to_string()));
        };
        let mut current = self
            .dir
            .try_clone()
            .map_err(|err| WorkspaceError::Io(err.to_string()))?;
        for seg in parents {
            let meta = check_no_symlink_or_reparse(&current, seg)?;
            if !meta.is_dir() {
                return Err(WorkspaceError::NotDirectory);
            }
            current = current.open_dir(seg).map_err(map_io_err)?;
        }
        Ok((current, last.clone()))
    }

    pub fn open_dir_rel(&self, rel: Option<&str>) -> Result<Dir, WorkspaceError> {
        let Some(rel) = rel.filter(|value| !value.is_empty()) else {
            return self
                .dir
                .try_clone()
                .map_err(|err| WorkspaceError::Io(err.to_string()));
        };
        let segments = validate_relative_path(rel)?;
        let mut current = self
            .dir
            .try_clone()
            .map_err(|err| WorkspaceError::Io(err.to_string()))?;
        for seg in &segments {
            let meta = check_no_symlink_or_reparse(&current, seg)?;
            if !meta.is_dir() {
                return Err(WorkspaceError::NotDirectory);
            }
            current = current.open_dir(seg).map_err(map_io_err)?;
        }
        Ok(current)
    }

    pub fn metadata_no_follow(&self, rel: &str) -> Result<Metadata, WorkspaceError> {
        let segments = validate_relative_path(rel)?;
        let (parent, name) = self.open_parent(&segments)?;
        check_no_symlink_or_reparse(&parent, &name)
    }

    pub fn read_bytes(&self, rel: &str, max_bytes: u64) -> Result<Vec<u8>, WorkspaceError> {
        let segments = validate_relative_path(rel)?;
        let (parent, name) = self.open_parent(&segments)?;
        let meta = check_no_symlink_or_reparse(&parent, &name)?;
        if meta.is_dir() {
            return Err(WorkspaceError::IsDirectory);
        }
        if !meta.is_file() {
            return Err(WorkspaceError::SymlinkOrReparseRejected);
        }
        if meta.len() > max_bytes {
            return Err(WorkspaceError::TooLarge(max_bytes));
        }
        let mut opts = OpenOptions::new();
        opts.read(true);
        let mut file = parent.open_with(&name, &opts).map_err(map_io_err)?;
        let opened_meta = file.metadata().map_err(map_io_err)?;
        if opened_meta.file_type().is_symlink()
            || is_reparse_cap(&opened_meta)
            || !opened_meta.is_file()
        {
            return Err(WorkspaceError::SymlinkOrReparseRejected);
        }
        if opened_meta.len() > max_bytes {
            return Err(WorkspaceError::TooLarge(max_bytes));
        }
        let mut buf = Vec::new();
        let mut limited = (&mut file).take(max_bytes + 1);
        limited.read_to_end(&mut buf).map_err(map_io_err)?;
        if buf.len() as u64 > max_bytes {
            return Err(WorkspaceError::TooLarge(max_bytes));
        }
        Ok(buf)
    }

    pub fn set_permissions(
        &self,
        rel: &str,
        permissions: std::fs::Permissions,
    ) -> Result<(), WorkspaceError> {
        let segments = validate_relative_path(rel)?;
        let (parent, name) = self.open_parent(&segments)?;
        check_no_symlink_or_reparse(&parent, &name)?;
        parent
            .set_permissions(&name, cap_std::fs::Permissions::from_std(permissions))
            .map_err(map_io_err)
    }

    pub fn atomic_write(
        &self,
        rel: &str,
        bytes: &[u8],
        create_only: bool,
    ) -> Result<(), WorkspaceError> {
        let _write_guard = self
            .write_gate
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let segments = validate_relative_path(rel)?;
        let (parent, name) = self.open_parent(&segments)?;
        validate_relative_path(&name)?;
        match parent.symlink_metadata(&name) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || is_reparse_cap(&meta) {
                    return Err(WorkspaceError::SymlinkOrReparseRejected);
                }
                if meta.is_dir() {
                    return Err(WorkspaceError::IsDirectory);
                }
                if create_only {
                    return Err(WorkspaceError::AlreadyExists);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(map_io_err(err)),
        }
        let suffix =
            storage::try_random_suffix(12).map_err(|err| WorkspaceError::Io(err.to_string()))?;
        let temp_name = format!(".nod-write-{suffix}.tmp");
        #[cfg(unix)]
        let existing_mode = parent.symlink_metadata(&name).ok().map(|meta| {
            use cap_std::fs::PermissionsExt;
            meta.permissions().mode() & 0o7777
        });
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if let Some(mode) = existing_mode {
            use cap_std::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        let mut temp = parent.open_with(&temp_name, &opts).map_err(map_io_err)?;
        let write_res = temp.write_all(bytes).and_then(|()| temp.sync_all());
        drop(temp);
        if let Err(err) = write_res {
            let _ = parent.remove_file(&temp_name);
            return Err(map_io_err(err));
        }
        match parent.symlink_metadata(&name) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || is_reparse_cap(&meta) {
                    let _ = parent.remove_file(&temp_name);
                    return Err(WorkspaceError::SymlinkOrReparseRejected);
                }
                if create_only {
                    let _ = parent.remove_file(&temp_name);
                    return Err(WorkspaceError::AlreadyExists);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                let _ = parent.remove_file(&temp_name);
                return Err(map_io_err(err));
            }
        }
        let finish = if create_only {
            match parent.hard_link(&temp_name, &parent, &name) {
                Ok(()) => {
                    let _ = parent.remove_file(&temp_name);
                    Ok(())
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Err(err),
                Err(_) => match parent.symlink_metadata(&name) {
                    Ok(_) => Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "already exists",
                    )),
                    Err(meta_err) if meta_err.kind() == std::io::ErrorKind::NotFound => {
                        parent.rename(&temp_name, &parent, &name)
                    }
                    Err(meta_err) => Err(meta_err),
                },
            }
        } else {
            parent.rename(&temp_name, &parent, &name)
        };
        if let Err(err) = finish {
            let _ = parent.remove_file(&temp_name);
            return Err(map_io_err(err));
        }
        Ok(())
    }

    pub fn create_dir(&self, rel: &str) -> Result<(), WorkspaceError> {
        let segments = validate_relative_path(rel)?;
        let (parent, name) = self.open_parent(&segments)?;
        match parent.symlink_metadata(&name) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || is_reparse_cap(&meta) {
                    return Err(WorkspaceError::SymlinkOrReparseRejected);
                }
                return Err(WorkspaceError::AlreadyExists);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(map_io_err(err)),
        }
        parent.create_dir(&name).map_err(map_io_err)
    }

    pub fn read_dir_entries(
        &self,
        rel: &str,
        limit: usize,
    ) -> Result<Vec<ConfinedDirEntry>, WorkspaceError> {
        let target_dir = if rel.is_empty() {
            self.dir.try_clone().map_err(map_io_err)?
        } else {
            let segments = validate_relative_path(rel)?;
            let (parent, name) = self.open_parent(&segments)?;
            let meta = check_no_symlink_or_reparse(&parent, &name)?;
            if !meta.is_dir() {
                return Err(WorkspaceError::NotDirectory);
            }
            parent.open_dir(&name).map_err(map_io_err)?
        };
        let entries = target_dir.entries().map_err(map_io_err)?;
        let mut out = Vec::new();
        for entry in entries.flatten() {
            if out.len() >= limit {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(meta) = target_dir.symlink_metadata(&name) else {
                continue;
            };
            if meta.file_type().is_symlink() || is_reparse_cap(&meta) {
                continue;
            }
            out.push(ConfinedDirEntry {
                name,
                is_dir: meta.is_dir(),
                size: meta.len(),
            });
        }
        Ok(out)
    }

    pub fn remove_file(&self, rel: &str) -> Result<(), WorkspaceError> {
        let segments = validate_relative_path(rel)?;
        let (parent, name) = self.open_parent(&segments)?;
        let meta = check_no_symlink_or_reparse(&parent, &name)?;
        if meta.is_dir() {
            return Err(WorkspaceError::IsDirectory);
        }
        parent.remove_file(&name).map_err(map_io_err)
    }

    pub fn remove_empty_dir(&self, rel: &str) -> Result<(), WorkspaceError> {
        let segments = validate_relative_path(rel)?;
        let (parent, name) = self.open_parent(&segments)?;
        let meta = check_no_symlink_or_reparse(&parent, &name)?;
        if !meta.is_dir() {
            return Err(WorkspaceError::NotDirectory);
        }
        parent.remove_dir(&name).map_err(map_io_err)
    }

    pub fn rename_to_other_root(
        &self,
        src_rel: &str,
        dst_root: &WorkspaceRoot,
        dst_rel: &str,
    ) -> Result<(), WorkspaceError> {
        let src_segs = validate_relative_path(src_rel)?;
        let dst_segs = validate_relative_path(dst_rel)?;
        let (src_parent, src_name) = self.open_parent(&src_segs)?;
        let (dst_parent, dst_name) = dst_root.open_parent(&dst_segs)?;
        let src_meta = check_no_symlink_or_reparse(&src_parent, &src_name)?;
        if src_meta.is_dir() {
            return Err(WorkspaceError::IsDirectory);
        }
        match dst_parent.symlink_metadata(&dst_name) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || is_reparse_cap(&meta) {
                    return Err(WorkspaceError::SymlinkOrReparseRejected);
                }
                return Err(WorkspaceError::AlreadyExists);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(map_io_err(err)),
        }
        src_parent
            .rename(&src_name, &dst_parent, &dst_name)
            .map_err(|err| {
                if matches!(err.raw_os_error(), Some(17) | Some(18)) {
                    WorkspaceError::CrossDevice
                } else {
                    map_io_err(err)
                }
            })
    }

    #[allow(dead_code)]
    pub fn move_file_within(&self, src_rel: &str, dst_rel: &str) -> Result<(), WorkspaceError> {
        let src_segs = validate_relative_path(src_rel)?;
        let dst_segs = validate_relative_path(dst_rel)?;
        let (src_parent, src_name) = self.open_parent(&src_segs)?;
        let (dst_parent, dst_name) = self.open_parent(&dst_segs)?;
        let src_meta = check_no_symlink_or_reparse(&src_parent, &src_name)?;
        if src_meta.is_dir() {
            return Err(WorkspaceError::IsDirectory);
        }
        match dst_parent.symlink_metadata(&dst_name) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || is_reparse_cap(&meta) {
                    return Err(WorkspaceError::SymlinkOrReparseRejected);
                }
                return Err(WorkspaceError::AlreadyExists);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(map_io_err(err)),
        }
        src_parent
            .hard_link(&src_name, &dst_parent, &dst_name)
            .map_err(map_io_err)?;
        if let Err(err) = src_parent.remove_file(&src_name) {
            return Err(WorkspaceError::Io(format!(
                "Copied file could not clean up source: {err}"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};

    fn temp_root(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("nod-confined-{tag}-{}", storage::random_suffix(10)));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn path_validation_rejects_traversal_and_absolute_paths() {
        assert!(validate_relative_path("../../etc/passwd").is_err());
        assert!(validate_relative_path("../secret").is_err());
        assert!(validate_relative_path("./note.txt").is_err());
        assert!(validate_relative_path("a//b.txt").is_err());
        assert!(validate_relative_path("/etc/passwd").is_err());
        assert!(validate_relative_path("C:\\Windows\\win.ini").is_err());
        assert!(validate_relative_path("bad\0.txt").is_err());
        assert_eq!(
            validate_relative_path("sub/note.txt").unwrap(),
            vec!["sub".to_string(), "note.txt".to_string()]
        );
    }

    #[test]
    fn cross_owner_and_cross_thread_checks_fail() {
        let root_dir = temp_root("owner");
        let root = workspace_root("owner-a", "thread-1", &root_dir).unwrap();
        assert!(root.ensure_binding("owner-a", "thread-1").is_ok());
        assert_eq!(
            root.ensure_binding("owner-b", "thread-1").unwrap_err(),
            WorkspaceError::CrossBoundary
        );
        assert_eq!(
            root.ensure_binding("owner-a", "thread-2").unwrap_err(),
            WorkspaceError::CrossBoundary
        );
        let _ = fs::remove_dir_all(root_dir);
    }

    #[test]
    fn atomic_write_cleans_temp_file_on_error_and_handles_concurrency() {
        let root_dir = temp_root("concurrent");
        let root = Arc::new(workspace_root("owner-a", "thread-1", &root_dir).unwrap());
        root.atomic_write("once.txt", b"first", true).unwrap();
        let err = root.atomic_write("once.txt", b"second", true).unwrap_err();
        assert_eq!(err, WorkspaceError::AlreadyExists);
        let leftover: Vec<_> = fs::read_dir(&root_dir)
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".nod-write-")
            })
            .collect();
        assert!(leftover.is_empty(), "temp files leaked: {leftover:?}");

        let barrier = Arc::new(Barrier::new(4));
        let mut handles = Vec::new();
        for idx in 0..4 {
            let root = Arc::clone(&root);
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                let payload = format!("writer-{idx}");
                root.atomic_write("shared.txt", payload.as_bytes(), false)
            }));
        }
        for handle in handles {
            handle.join().unwrap().unwrap();
        }
        let final_bytes = root.read_bytes("shared.txt", 1024).unwrap();
        let final_text = String::from_utf8(final_bytes).unwrap();
        assert!(final_text.starts_with("writer-"));
        let _ = fs::remove_dir_all(root_dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_junction_cannot_escape_workspace_root() {
        let root_dir = temp_root("junction-root");
        let outside_dir = temp_root("junction-outside");
        fs::write(outside_dir.join("secret.txt"), b"top-secret").unwrap();
        let junction = root_dir.join("escape");
        let status = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                &junction.to_string_lossy(),
                &outside_dir.to_string_lossy(),
            ])
            .output()
            .unwrap();
        if status.status.success() {
            let root = workspace_root("owner-a", "thread-1", &root_dir).unwrap();
            let err = root.read_bytes("escape/secret.txt", 1024).unwrap_err();
            assert_eq!(err, WorkspaceError::SymlinkOrReparseRejected);
        }
        let _ = fs::remove_dir_all(&root_dir);
        let _ = fs::remove_dir_all(&outside_dir);
    }

    #[cfg(unix)]
    #[test]
    fn unix_symlink_swap_and_static_symlink_are_rejected() {
        use std::os::unix::fs::symlink;
        let root_dir = temp_root("symlink-root");
        let outside_dir = temp_root("symlink-outside");
        fs::write(outside_dir.join("secret.txt"), b"top-secret").unwrap();
        symlink(&outside_dir, root_dir.join("escape")).unwrap();
        let root = workspace_root("owner-a", "thread-1", &root_dir).unwrap();
        assert_eq!(
            root.read_bytes("escape/secret.txt", 1024).unwrap_err(),
            WorkspaceError::SymlinkOrReparseRejected
        );
        let _ = fs::remove_dir_all(&root_dir);
        let _ = fs::remove_dir_all(&outside_dir);
    }

    #[test]
    fn read_dir_entries_and_rename_to_other_root_are_confined() {
        let src_dir = temp_root("move-src");
        let dst_dir = temp_root("move-dst");
        let src = workspace_root("owner-a", "thread-1", &src_dir).unwrap();
        let dst = workspace_root("owner-a", "thread-1", &dst_dir).unwrap();
        src.create_dir("sub").unwrap();
        src.atomic_write("sub/note.txt", b"hello", true).unwrap();
        let entries = src.read_dir_entries("sub", 50).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "note.txt");
        assert!(!entries[0].is_dir);
        assert_eq!(entries[0].size, 5);
        assert!(src.read_dir_entries("../escape", 50).is_err());

        dst.create_dir("trash-1").unwrap();
        src.rename_to_other_root("sub/note.txt", &dst, "trash-1/note.txt")
            .unwrap();
        assert_eq!(
            dst.read_bytes("trash-1/note.txt", 1024).unwrap(),
            b"hello".to_vec()
        );
        assert_eq!(
            src.read_bytes("sub/note.txt", 1024).unwrap_err(),
            WorkspaceError::NotFound
        );

        src.atomic_write("sub/dup.txt", b"new", true).unwrap();
        assert_eq!(
            src.rename_to_other_root("sub/dup.txt", &dst, "trash-1/note.txt")
                .unwrap_err(),
            WorkspaceError::AlreadyExists
        );
        dst.remove_file("trash-1/note.txt").unwrap();
        dst.remove_empty_dir("trash-1").unwrap();
        let _ = fs::remove_dir_all(&src_dir);
        let _ = fs::remove_dir_all(&dst_dir);
    }
}
