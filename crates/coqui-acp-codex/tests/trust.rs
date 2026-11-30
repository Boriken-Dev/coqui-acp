//! The one trust line in Codex's `config.toml`: added or refreshed without touching anything else, and never into a file whose form
//! it cannot be sure of.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

use coqui_acp_codex::trust::{edited, set_trusted_hash};

const KEY: &str = r"C:\<session-flags>\config.toml:pre_tool_use:0:0";
const OLD: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const NEW: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";

fn table(hash: &str) -> String {
    format!("[hooks.state.'{KEY}']\ntrusted_hash = \"{hash}\"\n")
}

#[test]
fn a_file_with_no_line_gets_it_at_the_end_and_everything_before_stays_as_it_was() {
    let before = "# my settings\nmodel = \"gpt\" # chosen\n\n[projects.'C:\\work']\ntrust_level = \"trusted\"\n\n[hooks.state.'other:pre_tool_use:0:0']\ntrusted_hash = \"sha256:abc\"\n";
    let after = edited(before, KEY, NEW).expect("ok").expect("changed");
    assert!(after.starts_with(before), "{after}");
    assert_eq!(&after[before.len()..], format!("\n{}", table(NEW)));
    // Nothing to do the second time.
    assert_eq!(edited(&after, KEY, NEW).expect("ok"), None);
}

#[test]
fn an_empty_file_and_one_without_a_final_newline() {
    assert_eq!(
        edited("", KEY, NEW).expect("ok").expect("changed"),
        table(NEW)
    );
    let after = edited("a = 1", KEY, NEW).expect("ok").expect("changed");
    assert_eq!(after, format!("a = 1\n\n{}", table(NEW)));
}

#[test]
fn a_line_with_another_hash_has_only_its_value_replaced_comments_and_other_tables_kept() {
    let before = format!(
        "# top\n[hooks.state.'other:pre_tool_use:0:0']\ntrusted_hash = \"{OLD}\"\n\n[hooks.state.'{KEY}']\nenabled = true # kept\ntrusted_hash = \"{OLD}\"   # the hash\n\n[tail]\nz = 1\n"
    );
    let after = edited(&before, KEY, NEW).expect("ok").expect("changed");
    let expected = format!(
        "# top\n[hooks.state.'other:pre_tool_use:0:0']\ntrusted_hash = \"{OLD}\"\n\n[hooks.state.'{KEY}']\nenabled = true # kept\ntrusted_hash = \"{NEW}\"   # the hash\n\n[tail]\nz = 1\n"
    );
    assert_eq!(after, expected);
}

#[test]
fn a_table_without_the_hash_gets_the_line_below_its_header() {
    let before = format!("[hooks.state.'{KEY}']\nenabled = true\n[next]\n");
    let after = edited(&before, KEY, NEW).expect("ok").expect("changed");
    assert_eq!(
        after,
        format!("[hooks.state.'{KEY}']\ntrusted_hash = \"{NEW}\"\nenabled = true\n[next]\n")
    );
}

#[test]
fn the_key_is_found_however_it_is_quoted_and_a_crlf_file_stays_crlf() {
    let escaped = KEY.replace('\\', "\\\\");
    let before = format!("[hooks . state . \"{escaped}\"]\r\ntrusted_hash = \"{OLD}\"\r\n");
    let after = edited(&before, KEY, NEW).expect("ok").expect("changed");
    assert_eq!(
        after,
        format!("[hooks . state . \"{escaped}\"]\r\ntrusted_hash = \"{NEW}\"\r\n")
    );
    let crlf = "a = 1\r\n";
    let after = edited(crlf, KEY, NEW).expect("ok").expect("changed");
    assert!(after.starts_with(crlf), "{after:?}");
    assert_eq!(
        after.matches('\n').count(),
        after.matches("\r\n").count(),
        "{after:?}"
    );
}

#[test]
fn a_header_or_a_key_inside_a_string_or_an_array_is_not_taken_for_one() {
    let before = format!(
        "text = \"\"\"\n[hooks.state.'{KEY}']\ntrusted_hash = \"x\"\n\"\"\"\nlist = [\n  \"[hooks.state.'{KEY}']\", # c\n  'a',\n]\nliteral = '''\n[hooks.state]\n'''\n"
    );
    let after = edited(&before, KEY, NEW).expect("ok").expect("changed");
    assert!(after.starts_with(&before), "the text is untouched");
    assert!(after.ends_with(&table(NEW)), "{after}");
}

#[test]
fn a_form_it_cannot_be_sure_of_is_refused_and_the_file_stays() {
    for text in [
        "hooks = { state = {} }\n".to_owned(),
        "[hooks]\nstate = {}\n".to_owned(),
        format!("[hooks.state]\n'{KEY}' = {{ trusted_hash = \"{OLD}\" }}\n"),
        format!("hooks.state.'{KEY}'.trusted_hash = \"{OLD}\"\n"),
        format!("[[hooks.state.'{KEY}']]\n"),
        format!("[hooks.state.'{KEY}'.sub]\n"),
        "a = \"does not end\n".to_owned(),
        "a = [1, 2\n".to_owned(),
        "[unclosed\n".to_owned(),
        "just words\n".to_owned(),
    ] {
        assert!(edited(&text, KEY, NEW).is_err(), "{text:?}");
    }
    // Dotted keys under other names do not stop the line.
    assert!(
        edited("hooks.state.'other'.trusted_hash = \"x\"\n", KEY, NEW)
            .expect("ok")
            .is_some()
    );
    // A hash with a quote or a control character is not written.
    assert!(edited("", KEY, "a\"b").is_err());
    assert!(edited("", "k\nk", NEW).is_err());
}

#[test]
fn the_file_is_replaced_whole_through_a_temporary_beside_it_and_a_refused_file_is_not_touched() {
    let folder = std::env::temp_dir().join(format!("coqui-acp-codex-trust-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let config = folder.join("home").join("config.toml");
    // No file, and not even its folder: made.
    assert!(set_trusted_hash(&config, KEY, OLD).expect("written"));
    assert_eq!(std::fs::read_to_string(&config).expect("read"), table(OLD));
    // The same hash: nothing is written.
    assert!(!set_trusted_hash(&config, KEY, OLD).expect("checked"));
    assert!(set_trusted_hash(&config, KEY, NEW).expect("written"));
    assert_eq!(std::fs::read_to_string(&config).expect("read"), table(NEW));
    let names: Vec<_> = std::fs::read_dir(config.parent().expect("a folder"))
        .expect("listed")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, ["config.toml"], "no temporary file is left");
    // A file it cannot be sure of stays as it is.
    let odd = "hooks = { state = {} }\n";
    std::fs::write(&config, odd).expect("written");
    let why = set_trusted_hash(&config, KEY, NEW).expect_err("refused");
    assert!(why.contains("left as it is"), "{why}");
    assert_eq!(std::fs::read_to_string(&config).expect("read"), odd);
    let _ = std::fs::remove_dir_all(&folder);
}
