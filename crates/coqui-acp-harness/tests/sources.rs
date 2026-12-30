//! The repository's Rust files are text: git and the tools that read a change take a file with a NUL byte for a binary.
#![allow(clippy::std_instead_of_core, clippy::std_instead_of_alloc)]

use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn no_tracked_rust_file_holds_a_nul_byte() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate is two folders below the repository");
    if !root.join(".git").exists() {
        eprintln!("not a git checkout: no file is tracked here");
        return;
    }
    let listed = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--", "*.rs"])
        .stdin(Stdio::null())
        .output()
        .expect("git runs in a checkout");
    assert!(
        listed.status.success(),
        "git ls-files: {}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let names = String::from_utf8(listed.stdout).expect("the names are UTF-8");
    let files: Vec<&str> = names.split('\0').filter(|name| !name.is_empty()).collect();
    assert!(
        files.contains(&"crates/coqui-acp-harness/src/lib.rs"),
        "the listing is of this repository"
    );
    let held: Vec<&str> = files
        .into_iter()
        // A tracked file that is deleted in the checkout has nothing to read.
        .filter(|name| std::fs::read(root.join(name)).is_ok_and(|bytes| bytes.contains(&0)))
        .collect();
    assert!(held.is_empty(), "write a NUL as \\0 in {held:?}");
}
