//! A directory only this user can reach, made once for a connection and removed when it ends, and the folders written below it.
//!
//! It is created non-recursively and refuses a path that already exists, so a directory another user made first is never taken.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where private directories are made: the user's runtime directory where there is one, else the temporary directory.
fn base() -> PathBuf {
    #[cfg(unix)]
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute() && dir.is_dir())
    {
        return runtime;
    }
    std::env::temp_dir()
}

#[cfg(unix)]
fn check(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt as _;
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir()
        || meta.mode() & 0o077 != 0
        || meta.uid() != rustix::process::geteuid().as_raw()
    {
        return Err(std::io::Error::other(
            "a directory that is not this user's alone",
        ));
    }
    Ok(())
}

/// Takes every right to `path` away from everyone but this user and the system, and from what it would inherit.
#[cfg(windows)]
fn protect(path: &Path) -> std::io::Result<()> {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let status = std::process::Command::new(root.join("System32").join("icacls.exe"))
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        // OWNER RIGHTS, so no name has to be looked up: the directory's creator is its owner.
        .arg("*S-1-3-4:(OI)(CI)F")
        .arg("*S-1-5-18:(OI)(CI)F")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            "the directory's rights could not be limited to this user",
        ))
    }
}

fn make(path: &Path, top: bool) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(false);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)?;
    #[cfg(unix)]
    check(path)?;
    #[cfg(windows)]
    if top {
        protect(path)?;
    }
    #[cfg(not(windows))]
    let _ = top;
    Ok(())
}

/// A random 128-bit value in hexadecimal.
///
/// # Errors
///
/// The system has no random source.
pub fn random_hex() -> std::io::Result<String> {
    let mut random = [0_u8; 16];
    getrandom::fill(&mut random).map_err(|error| std::io::Error::other(error.to_string()))?;
    Ok(data_encoding::HEXLOWER.encode(&random))
}

/// A private directory with a name of its own, made at its first use and removed, with all it holds, when this is dropped.
#[derive(Debug)]
pub struct Private {
    path: PathBuf,
    made: OnceLock<Result<(), String>>,
}

impl Private {
    /// A directory named `PREFIX-PID-RANDOM` in the user's runtime or temporary directory; nothing is made until [`Self::ensure`].
    #[must_use]
    pub fn new(prefix: &str) -> Self {
        Self::under(&base(), prefix)
    }

    /// As [`Self::new`], in `dir`.
    #[must_use]
    pub fn under(dir: &Path, prefix: &str) -> Self {
        let name = random_hex().unwrap_or_default();
        Self {
            path: dir.join(format!("{prefix}-{}-{name}", std::process::id())),
            made: OnceLock::new(),
        }
    }

    /// Where it is, made or not.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Makes it, once, and answers where it is.
    ///
    /// # Errors
    ///
    /// It cannot be made or is not this user's alone.
    pub fn ensure(&self) -> std::io::Result<&Path> {
        self.made
            .get_or_init(|| make(&self.path, true).map_err(|error| error.to_string()))
            .as_ref()
            .map(|()| self.path.as_path())
            .map_err(|why| std::io::Error::other(why.clone()))
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        if self.made.get().is_some_and(Result::is_ok) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// A folder below a [`Private`] one, removed when this is dropped.
#[derive(Debug)]
pub struct Written(PathBuf);

fn plain(path: &str) -> std::io::Result<()> {
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(std::io::Error::other("a path that is not plain"));
    }
    Ok(())
}

impl Written {
    /// A new folder below `under` holding `files`.
    ///
    /// # Errors
    ///
    /// A file's path is not plain, or the folder or a file cannot be made.
    pub fn create(under: &Path, files: &BTreeMap<String, Vec<u8>>) -> std::io::Result<Self> {
        let root = under.join(random_hex()?);
        make(&root, false)?;
        let written = Self(root);
        for (path, bytes) in files {
            written.add(path, bytes)?;
        }
        Ok(written)
    }

    /// The folder everything is written under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.0
    }

    /// Writes one more file, at a plain relative path.
    ///
    /// # Errors
    ///
    /// The path is not plain or the file exists or cannot be written.
    pub fn add(&self, path: &str, bytes: &[u8]) -> std::io::Result<()> {
        plain(path)?;
        let mut target = self.0.clone();
        target.extend(path.split('/'));
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::io::Write::write_all(
            &mut std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?,
            bytes,
        )
    }

    /// The absolute path of `below` in the folder, `""` for the folder.
    #[must_use]
    pub fn path(&self, below: &str) -> String {
        let mut path = self.0.clone();
        if !below.is_empty() {
            path.extend(below.split('/'));
        }
        path.to_string_lossy().into_owned()
    }
}

impl Drop for Written {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
