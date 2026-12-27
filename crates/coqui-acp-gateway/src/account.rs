//! Gateway settings and the sign-in method that makes an account.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString as _};
use alloc::vec::Vec;
use core::fmt;

use coqui_acp_api::guatiao::{FromValue, Schema, ToValue, Value as GValue};
use coqui_acp_api::service::{self, AddressError};
use coqui_acp_api::standard::{is_standard, well_known};
use coqui_acp_api::{
    AccountKindInfo, AccountOffer, EndpointSlot, LoginMethodInfo, MODEL_API, StandardSettings,
};

/// The id of the account kind, and of the sign-in method that makes it.
pub const ACCOUNT_KIND: &str = "api-gateway";

/// The setting that holds the address.
pub const BASE_URL: &str = "base_url";

/// The setting that holds the standards the address speaks, which a host reads as what the account provides.
pub const STANDARDS: &str = "standards";

/// The setting that holds, for a standard the address speaks, the address a program is given and the credential key its key is given
/// under.
pub const BY_STANDARD: &str = "by_standard";

/// The sign-in input that names an address for some standards: `standard=address` pairs.
pub const ADDRESSES: &str = "addresses";

/// The sign-in input that names how the key is sent for some standards: `standard=credential` pairs.
pub const CREDENTIALS: &str = "credentials";

/// Why API gateway settings or inputs could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A standard identifier in `standards` is invalid.
    InvalidStandardId,
    /// `standards` named no standard.
    NoStandards,
    /// An entry in `addresses` or `credentials` is not formatted as `standard=value`.
    MalformedPair(String),
    /// A well-known standard does not take the given credential key.
    WrongStandardCredential {
        /// The standard identifier.
        standard: String,
        /// The credential key that was supplied.
        key: String,
        /// The credential key names accepted by the standard.
        expected: String,
    },
    /// A credential key does not have a valid key identifier format.
    InvalidCredentialKey(String),
    /// An address is not a valid `http` or `https` URL.
    Address(AddressError),
    /// The settings or inputs are not the shape the kind takes: a key it lacks, a value of another kind, a missing table.
    Shape(String),
    /// The required `base_url` setting is missing or empty.
    MissingBaseUrl,
    /// The required `standards` setting is missing or empty.
    MissingStandards,
    /// A `standard=value` pair inside `addresses` or `credentials` is malformed.
    InvalidPair {
        /// The input field name (`addresses` or `credentials`).
        input: String,
        /// The malformed pair entry.
        part: String,
    },
    /// A standard was referenced in `by_standard`, `addresses`, or `credentials`, but is not listed in `standards`.
    StandardNotSpoken(String),
    /// A per-standard override address is not a valid `http` or `https` URL.
    InvalidStandardAddress {
        /// The standard identifier.
        standard: String,
        /// Why the address was rejected.
        error: AddressError,
    },
}

impl From<AddressError> for Error {
    fn from(error: AddressError) -> Self {
        Self::Address(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidStandardId => f.write_str(
                "a standard is named by lower-case letters, digits and single hyphens, starting with a letter (`openai-api`)",
            ),
            Self::NoStandards => f.write_str("name at least one standard the address speaks"),
            Self::MalformedPair(part) => write!(f, "`{part}` is not `standard=value`"),
            Self::WrongStandardCredential {
                standard,
                key,
                expected,
            } => write!(f, "{standard} takes its key as {expected}, not {key}"),
            Self::InvalidCredentialKey(key) => write!(
                f,
                "`{key}` is not a credential key (lower-case letters, digits and underscores, starting with a letter)"
            ),
            Self::Address(error) => error.fmt(f),
            Self::Shape(why) => write!(f, "the settings are refused: {why}"),
            Self::MissingBaseUrl => f.write_str("base_url is the address of the gateway"),
            Self::MissingStandards => f.write_str("standards lists what the address speaks"),
            Self::InvalidPair { input, part } => {
                write!(f, "{input}: `{part}` is not `standard=value`")
            }
            Self::StandardNotSpoken(standard) => write!(
                f,
                "{standard} is named for an address or a key, and the address does not speak it"
            ),
            Self::InvalidStandardAddress { standard, error } => {
                write!(f, "the address for {standard}: {error}")
            }
        }
    }
}

impl core::error::Error for Error {}

/// Splits `text` (ids separated by commas or white space) into standard ids, each once, in the order given.
///
/// # Errors
///
/// No id, or one that is not an id a standard can be.
pub fn parse_standards(text: &str) -> Result<Vec<String>, Error> {
    let mut found: Vec<String> = Vec::new();
    for id in text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|id| !id.is_empty())
    {
        if !is_standard(id) {
            return Err(Error::InvalidStandardId);
        }
        if !found.iter().any(|each| each == id) {
            found.push(id.to_owned());
        }
    }
    if found.is_empty() {
        return Err(Error::NoStandards);
    }
    Ok(found)
}

/// Splits `text` (`name=value` pairs separated by commas or white space) into its pairs, in the order given.
///
/// # Errors
///
/// A part that is not `name=value`.
pub fn parse_pairs(text: &str) -> Result<Vec<(String, String)>, Error> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((name, value)) if !name.is_empty() && !value.is_empty() => {
                Ok((name.to_owned(), value.to_owned()))
            }
            _ => Err(Error::MalformedPair(part.to_owned())),
        })
        .collect()
}

/// Whether `key` is a credential key the standard `standard` takes: one of the keys it names when it is a well-known standard, else
/// any key written as a name (lower-case letters, digits and underscores, starting with a letter).
///
/// # Errors
///
/// Why it is not.
pub fn check_credential(standard: &str, key: &str) -> Result<(), Error> {
    if let Some(known) = well_known(standard) {
        return if known.credentials.contains(&key) {
            Ok(())
        } else {
            Err(Error::WrongStandardCredential {
                standard: standard.to_owned(),
                key: key.to_owned(),
                expected: known.credentials.join(" or "),
            })
        };
    }
    let name = key
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if name {
        Ok(())
    } else {
        Err(Error::InvalidCredentialKey(key.to_owned()))
    }
}

/// Whether `url` is an address a key may be sent to: an `http` or `https` one with a host and no login in it. Plain `http` is the
/// person's choice wherever it goes.
///
/// # Errors
///
/// Why it is not.
pub fn check_address(url: &str) -> Result<(), Error> {
    service::check_address(url).map_err(Error::from)
}

/// The settings of an account of this kind, as its table holds them.
#[derive(ToValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
#[non_exhaustive]
pub struct Settings {
    /// Where the gateway is, as each program that runs on the account takes it: `https://llm.example.com`. A program adds its own path to it, and some expect it to end in `/v1` where others do not: name the address of a standard that differs in `by_standard`.
    #[schema(title = "Address", format = "uri", destination = "origin")]
    pub base_url: String,
    /// The credential standards the address accepts a key for, such as `openai-api` and `anthropic-api`. Every program that takes one of them runs on this account.
    #[schema(title = "Standards it speaks", annotate("x-provides", true))]
    pub standards: Vec<String>,
    /// For a standard the address speaks: `base_url`, where a program that applies the account as that standard is sent in place of the address above (`https://llm.example.com/v1`), and `credential`, the key the account's key is given under for it (`auth_token` sends it as a bearer token where the standard takes one, `api_key` as a key).
    #[map(default, skip_serializing_if = BTreeMap::is_empty)]
    #[schema(
        title = "Address and key form for each standard",
        annotate("x-by-standard", true)
    )]
    pub by_standard: BTreeMap<String, StandardSettings>,
}

/// The standards as written: text of ids separated by commas or white space, or a list of ids.
#[derive(FromValue)]
#[map(crate = ::coqui_acp_api::guatiao, untagged)]
enum Listed {
    Text(String),
    List(Vec<String>),
}

/// Everything a table of settings or the inputs of a sign-in may say, as written.
#[derive(FromValue)]
#[map(crate = ::coqui_acp_api::guatiao, deny_unknown_fields)]
struct Written {
    base_url: Option<String>,
    standards: Option<Listed>,
    by_standard: Option<BTreeMap<String, StandardSettings>>,
    addresses: Option<String>,
    credentials: Option<String>,
}

/// What a sign-in asks before it runs: the address and the standards, as text.
#[derive(Schema)]
#[expect(
    dead_code,
    reason = "a form is only its schema: the derive reads the fields"
)]
#[map(crate = ::coqui_acp_api::guatiao)]
struct Inputs {
    /// Where the gateway is: `https://llm.example.com`.
    #[schema(title = "Address", format = "uri")]
    base_url: String,
    /// Ids separated by commas, such as `openai-api, anthropic-api`. Every program that takes one of them runs on this account.
    #[schema(title = "Standards it speaks", examples("openai-api, anthropic-api"))]
    standards: String,
    /// `standard=address` pairs, separated by commas, for a standard the address above does not serve: `openai-api=https://llm.example.com/v1`. Optional.
    #[schema(title = "Address for a standard")]
    addresses: Option<String>,
    /// `standard=credential` pairs, separated by commas, for a standard that takes its key another way than `api_key`: `anthropic-api=auth_token` sends it as a bearer token. Optional.
    #[schema(title = "How the key is sent for a standard")]
    credentials: Option<String>,
}

/// The settings of the kind and the key the sign-in asks: the table an account holds, and its credential.
#[derive(Schema)]
#[expect(
    dead_code,
    reason = "a form is only its schema: the derive reads the fields"
)]
#[map(crate = ::coqui_acp_api::guatiao)]
struct Form {
    #[map(flatten)]
    settings: Settings,
    /// The key the gateway gave you.
    #[schema(title = "Key", sensitive)]
    api_key: String,
}

impl Settings {
    /// Reads the settings from a table, where `standards` is a list of ids or text of ids separated by commas or white space.
    /// `by_standard` is a table keyed by the standards' ids; `addresses` and `credentials`, as a sign-in's inputs have them, are text
    /// of `standard=address` and `standard=credential` pairs, and name the same things.
    ///
    /// # Errors
    ///
    /// A missing or wrong address or standard, a standard the address does not speak named for an address or a key, a key the
    /// kind lacks, or a table that is not the shape the kind takes.
    pub fn from_value(table: &GValue) -> Result<Self, Error> {
        Self::from_value_or(table, &[])
    }

    /// [`from_value`](Self::from_value), where a table that names no `standards` speaks `spoken`: what a host that holds the
    /// account says it provides.
    ///
    /// # Errors
    ///
    /// As [`from_value`](Self::from_value).
    pub fn from_value_or(table: &GValue, spoken: &[String]) -> Result<Self, Error> {
        let written =
            Written::from_value(table).map_err(|error| Error::Shape(error.to_string()))?;
        let base_url = written
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .ok_or(Error::MissingBaseUrl)?;
        check_address(base_url)?;
        let standards = match written.standards {
            Some(Listed::Text(text)) => parse_standards(&text)?,
            Some(Listed::List(listed)) => parse_standards(&listed.join(" "))?,
            None if spoken.is_empty() => return Err(Error::MissingStandards),
            None => parse_standards(&spoken.join(" "))?,
        };
        let mut by_standard = written.by_standard.unwrap_or_default();
        for (input, text, address) in [
            (ADDRESSES, written.addresses, true),
            (CREDENTIALS, written.credentials, false),
        ] {
            let Some(text) = text else { continue };
            let pairs = parse_pairs(&text).map_err(|error| match error {
                Error::MalformedPair(part) => Error::InvalidPair {
                    input: input.to_owned(),
                    part,
                },
                other => other,
            })?;
            for (standard, value) in pairs {
                let slot = by_standard.entry(standard).or_default();
                if address {
                    slot.base_url = Some(value);
                } else {
                    slot.credential = Some(value);
                }
            }
        }
        for (standard, slot) in &mut by_standard {
            if !standards.contains(standard) {
                return Err(Error::StandardNotSpoken(standard.clone()));
            }
            if let Some(url) = &slot.base_url {
                service::check_address(url).map_err(|error| Error::InvalidStandardAddress {
                    standard: standard.clone(),
                    error,
                })?;
                slot.base_url = Some(url.trim_end_matches('/').to_owned());
            }
            if let Some(key) = &slot.credential {
                check_credential(standard, key)?;
            }
        }
        by_standard.retain(|_, slot| slot.base_url.is_some() || slot.credential.is_some());
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            standards,
            by_standard,
        })
    }

    /// The address a program that applies the account as `standard` is given: the one the account names for it, else its own.
    #[must_use]
    pub fn address_for(&self, standard: &str) -> &str {
        self.by_standard
            .get(standard)
            .and_then(|slot| slot.base_url.as_deref())
            .unwrap_or(&self.base_url)
    }
}

/// The schema of the account's settings, and of its key: the standards property is marked `"x-provides": true`, the table of
/// addresses and key forms `"x-by-standard": true`, and the key `writeOnly` and `x-sensitive`.
///
/// # Panics
///
/// Never: the schema of a derived type builds.
#[must_use]
pub fn settings_schema() -> GValue {
    Form::schema().expect("a derived schema builds")
}

/// What the sign-in asks before it runs: the address and the standards, as text.
///
/// # Panics
///
/// Never: the schema of a derived type builds.
#[must_use]
pub fn inputs_schema() -> GValue {
    Inputs::schema().expect("a derived schema builds")
}

/// The kind and the sign-in method that make an account of it.
#[must_use]
pub fn offer() -> AccountOffer {
    let mut kind = AccountKindInfo::new(ACCOUNT_KIND, "API gateway").key(true);
    kind.description = "An address that speaks one or several of the APIs agents use, and a key for it (a gateway or proxy in front of many models). Every program that takes one of the standards you name runs on it.".to_owned();
    kind.settings = settings_schema();
    kind.endpoints = vec![EndpointSlot::new(MODEL_API).key(BASE_URL)];
    kind.notices = vec![
        "the key is sent to the address you gave, by each program that runs on the account"
            .to_owned(),
    ];
    let mut method =
        LoginMethodInfo::new(ACCOUNT_KIND, "A gateway's address and key", ACCOUNT_KIND);
    method.description = "Names an address, the standards it speaks and a key for it. The key is asked in the form only your application reads and kept as a secret.".to_owned();
    method.inputs = inputs_schema();
    let mut offer = AccountOffer::new();
    offer.kinds = vec![kind];
    offer.logins = vec![method];
    offer
}

#[cfg(test)]
mod destination_tests {
    use coqui_acp_api::guatiao::schema::{SchemaRef, UnredactError, inline_refs, unredact};
    use coqui_acp_api::guatiao::{List, Map, Value};

    /// An account's table: its address, the address one standard has of its own, and its key.
    fn table(address: &str, own: Option<&str>, key: &str) -> Value {
        let mut table = Map::new();
        table.set("base_url", address);
        let standards: List = ["openai-api"].into_iter().collect();
        table.set("standards", standards);
        if let Some(own) = own {
            let mut standard = Map::new();
            standard.set("base_url", own);
            let mut by_standard = Map::new();
            by_standard.set("openai-api", standard);
            table.set("by_standard", by_standard);
        }
        table.set("api_key", key);
        table.into()
    }

    /// The secrets `submitted` asks for again when written over `stored`.
    fn asked_again(submitted: &Value, stored: &Value) -> Vec<String> {
        let schema = inline_refs(&super::settings_schema()).expect("the schema's references");
        let schema = SchemaRef::new(&schema).expect("a schema");
        match unredact(schema, submitted, stored, "***") {
            Ok(_) => Vec::new(),
            Err(UnredactError::Refused(bound)) => {
                bound.into_iter().map(|bound| bound.key).collect()
            }
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_changed_address_of_the_account_or_of_a_standard_asks_for_the_key_again() {
        let one = "https://one.example";
        let two = "https://two.example";
        let stored = table(one, Some("https://own.example/v1"), "kept");
        let unchanged = table(one, Some("https://own.example/v2"), "***");
        assert!(asked_again(&unchanged, &stored).is_empty());
        for submitted in [
            table(two, Some("https://own.example/v1"), "***"),
            table(one, Some("https://other.example/v1"), "***"),
        ] {
            assert_eq!(
                asked_again(&submitted, &stored),
                ["api_key"],
                "{submitted:?}"
            );
        }
        // Without its entry a standard is at the account's address, which has the key already.
        assert!(asked_again(&table(one, None, "***"), &stored).is_empty());
        // A standard given an address the account did not have.
        let without = table(one, None, "kept");
        assert_eq!(
            asked_again(
                &table(one, Some("https://other.example/v1"), "***"),
                &without
            ),
            ["api_key"]
        );
    }
}
