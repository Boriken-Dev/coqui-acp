//! Where a history import writes: folders and files only their owner can open, and never under a project directory that is a link.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io;
use std::path::Path;

/// Makes `path` and its missing parents, each made one created `0700` on Unix (a folder that exists keeps its mode); on other
/// platforms as `create_dir_all` does.
///
/// # Errors
///
/// The I/O error of the first folder that could not be made.
pub fn create_dir_all(path: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Creates `path`, which must not exist, for writing: `0600` on Unix.
///
/// # Errors
///
/// The I/O error of `open`, `AlreadyExists` when the file is there.
pub fn create_new(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Refuses a project directory that is a symbolic link: the transcript would be filed under the link's own name while the
/// harness works in what it points to.
///
/// A directory that does not exist here (a path on another machine) is not a link, and is accepted.
///
/// # Errors
///
/// The reason, naming the path.
pub fn refuse_link(cwd: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(cwd) {
        Ok(meta) if meta.file_type().is_symlink() => Err(format!(
            "the project directory {} is a symbolic link; name the directory it points to",
            cwd.display()
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("coqui-history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_missing_directory_is_not_a_link_and_a_link_is_named() {
        let base = scratch("link");
        assert!(refuse_link(&base.join("elsewhere")).is_ok());
        assert!(refuse_link(&base).is_ok());
        #[cfg(unix)]
        {
            let link = base.join("link");
            std::os::unix::fs::symlink(&base, &link).unwrap();
            let why = refuse_link(&link).unwrap_err();
            assert!(why.contains(&link.display().to_string()), "{why}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn made_folders_and_files_are_private_and_an_existing_one_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let base = scratch("mode");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        let deep = base.join("a").join("b");
        create_dir_all(&deep).unwrap();
        assert_eq!(mode(&base), 0o755);
        assert_eq!(mode(&base.join("a")), 0o700);
        assert_eq!(mode(&deep), 0o700);
        let file = deep.join("f");
        drop(create_new(&file).unwrap());
        assert_eq!(mode(&file), 0o600);
        assert_eq!(
            create_new(&file).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
