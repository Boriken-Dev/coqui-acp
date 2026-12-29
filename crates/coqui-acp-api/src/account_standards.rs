//! Standards and application overrides read from an account's settings.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use guatiao::schema::SchemaRef;
use guatiao::{FromValue, List, Map, Schema, ToValue, TryAsRef, Value};

use crate::{AccountKindInfo, BY_STANDARD, PROVIDES, PROVIDES_BY_VALUE, standard::is_standard};

/// The standards and their application as declared by one kind's settings schema.
#[derive(Debug)]
pub struct AccountStandards<'a> {
    kind: &'a AccountKindInfo,
    list_key: Option<&'a str>,
    by_standard_key: Option<&'a str>,
    by_value: Option<(&'a str, BTreeMap<String, Vec<String>>)>,
}

impl<'a> AccountStandards<'a> {
    /// Reads the settings schema of `kind`.
    #[must_use]
    pub fn new(kind: &'a AccountKindInfo) -> Self {
        let schema = SchemaRef::new(&kind.settings);
        let fields = || schema.iter().flat_map(SchemaRef::fields);
        let marked = |note| {
            fields().find_map(|field| {
                bool::from_value(field.extra(note)?)
                    .ok()?
                    .then(|| field.key())
            })
        };
        Self {
            kind,
            list_key: marked(PROVIDES),
            by_standard_key: marked(BY_STANDARD),
            by_value: fields().find_map(|field| {
                let choices = BTreeMap::from_value(field.extra(PROVIDES_BY_VALUE)?).ok()?;
                Some((field.key(), choices))
            }),
        }
    }

    /// The setting marked with [`PROVIDES`], whose list is the account's standards.
    #[must_use]
    pub fn list_key(&self) -> Option<&'a str> {
        self.list_key
    }

    /// The setting marked with [`BY_STANDARD`], keyed by standard id.
    #[must_use]
    pub fn by_standard_key(&self) -> Option<&'a str> {
        self.by_standard_key
    }

    /// The setting marked with [`PROVIDES_BY_VALUE`] and the standards each of its values selects.
    #[must_use]
    pub fn by_value(&self) -> Option<(&'a str, &BTreeMap<String, Vec<String>>)> {
        self.by_value.as_ref().map(|(key, choices)| (*key, choices))
    }

    /// The account's standards, once each in settings order. A marked list takes precedence over
    /// a by-value setting. An absent list or an unmapped value uses the kind's own standards.
    /// A present value of the wrong type for a marked list supplies no standards.
    #[must_use]
    pub fn provided(&self, settings: Option<&Map>) -> Vec<String> {
        if let Some(key) = self.list_key {
            return settings.and_then(|map| map.get(key)).map_or_else(
                || self.kind.provides.clone(),
                |value| {
                    let list =
                        TryAsRef::<List>::try_as_ref(value).map_or(&[][..], |list| &list[..]);
                    unique_ids(list.iter().filter_map(TryAsRef::<str>::try_as_ref))
                },
            );
        }
        let listed = self.by_value().and_then(|(key, choices)| {
            let value = TryAsRef::<str>::try_as_ref(settings?.get(key)?)?;
            choices.get(value)
        });
        listed.map_or_else(
            || self.kind.provides.clone(),
            |ids| unique_ids(ids.iter().map(String::as_str)),
        )
    }

    /// The account's endpoint and credential overrides for `standard`. Missing or empty
    /// fields use the account's ordinary endpoint and credential key.
    #[must_use]
    pub fn applied_as(&self, settings: Option<&Map>, standard: &str) -> StandardSettings {
        let entry = self
            .by_standard_key
            .and_then(|key| settings?.get(key))
            .and_then(|value| entry(value, standard));
        let named = |key| {
            TryAsRef::<str>::try_as_ref(entry?.get(key)?)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        StandardSettings {
            base_url: named("base_url"),
            credential: named("credential"),
        }
    }
}

fn entry<'a>(value: &'a Value, standard: &str) -> Option<&'a Map> {
    let value = TryAsRef::<Map>::try_as_ref(value)?.get(standard)?;
    TryAsRef::<Map>::try_as_ref(value)
}

fn unique_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut found = Vec::new();
    for id in ids.filter(|id| is_standard(id)) {
        if !found.iter().any(|each| each == id) {
            found.push(id.to_owned());
        }
    }
    found
}

/// Settings for applying an account as one standard. A host applies these to the account's
/// model endpoint and credential when handing it to a harness that uses that standard.
#[derive(ToValue, FromValue, Schema, Clone, Default, PartialEq, Eq)]
#[map(crate = guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct StandardSettings {
    /// The address for this standard, in place of the account's own.
    #[schema(format = "uri", destination = "origin")]
    pub base_url: Option<String>,
    /// The key the account's credential is given under for this standard (`auth_token` for a bearer token).
    pub credential: Option<String>,
}

/// The address is a setting of the account, which may hold a secret: only whether there is one.
impl core::fmt::Debug for StandardSettings {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StandardSettings")
            .field("base_url", &self.base_url.as_ref().map(|_| "[redacted]"))
            .field("credential", &self.credential)
            .finish()
    }
}
