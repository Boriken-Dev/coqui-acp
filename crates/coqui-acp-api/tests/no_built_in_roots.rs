//! No certificate list is compiled into anything built from this workspace: servers are verified against the system's.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

/// The lock file holds every package any member can pull with any feature, on any target, so a dependency or a
/// feature that brings the list in shows here.
#[test]
fn the_lock_file_holds_no_built_in_certificate_list() {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
        .expect("the workspace's Cargo.lock");
    let holds = |package: &str| {
        lock.lines()
            .any(|line| line == format!("name = \"{package}\""))
    };
    assert!(holds("ureq"), "this is not the workspace's lock file");
    assert!(
        !holds("webpki-roots"),
        "`cargo tree --target all --all-features -i webpki-roots` names who brings it in; ureq's `rustls` feature does"
    );
}
