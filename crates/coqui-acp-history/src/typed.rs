//! The history types as typed values: serde, and the guatiao conversions the provider types use.
//!
//! A line is its JSON envelope (`method`, `params`, `at`, `_meta`) and a document its header and lines, so a value that
//! crosses a typed channel is the history the file would hold. Reading goes through the checks a reader makes: a value the
//! format refuses is an error, and a document whose header carries a digest is read only when the body matches it. The
//! guatiao conversions are written through serde; the schema of each type is "anything", since the envelope's payloads
//! are the protocol's free-form objects.

use guatiao::schema::KindBuilder;
use guatiao::value::alloc::Alloc;
use guatiao::value::error::ValueError;
use guatiao::{FromValue, MapError, Schema, ToValue};
use serde::de::{self, Deserializer};
use serde::ser::{SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::line::params_of;
use crate::{Body, Document, Header, Line, Stop, Trigger};

impl Serialize for Line {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.envelope().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Line {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Line::from_value(value, 0).map_err(de::Error::custom)
    }
}

impl Serialize for Body {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut envelope = Map::new();
        envelope.insert("method".into(), Value::String(self.method().into()));
        if let Some(params) = params_of(self) {
            envelope.insert("params".into(), params);
        }
        envelope.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Line::deserialize(deserializer)?.body)
    }
}

impl Serialize for Stop {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Stop {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Stop::from_name(&name).ok_or_else(|| de::Error::custom("a stop reason the format defines"))
    }
}

impl Serialize for Trigger {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
        })
    }
}

impl<'de> Deserialize<'de> for Trigger {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match String::deserialize(deserializer)?.as_str() {
            "auto" => Ok(Self::Auto),
            "manual" => Ok(Self::Manual),
            _ => Err(de::Error::custom("`auto` or `manual`")),
        }
    }
}

impl<'de> Deserialize<'de> for Header {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Header::from_value(value).map_err(de::Error::custom)
    }
}

impl Serialize for Document {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("Document", 2)?;
        state.serialize_field("header", &self.header)?;
        state.serialize_field("lines", &self.lines)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for Document {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Parts {
            header: Header,
            lines: Vec<Line>,
        }
        let Parts { header, lines } = Parts::deserialize(deserializer)?;
        let document = Document { header, lines };
        document.check().map_err(de::Error::custom)?;
        if let Some(digest) = &document.header.digest {
            let body = document.body_digest().map_err(de::Error::custom)?;
            if *digest != body {
                return Err(de::Error::custom(
                    "the header's digest does not name these lines",
                ));
            }
        }
        Ok(document)
    }
}

/// `ToValue`, `FromValue` and `Schema` through serde, for a type whose serde form is the history format's own.
macro_rules! guatiao_through_serde {
    ($($type:ty),+) => {$(
        impl ToValue for $type {
            fn to_value_in(&self, alloc: Alloc) -> Result<guatiao::Value, ValueError> {
                guatiao_serde::adapt::to_value_in(self, alloc)
            }
        }

        impl FromValue for $type {
            fn from_value(value: &guatiao::Value) -> Result<Self, MapError> {
                guatiao_serde::adapt::from_value(value)
            }
        }

        impl Schema for $type {
            fn kind(alloc: Alloc) -> KindBuilder {
                KindBuilder::any_in(alloc)
            }
        }
    )+};
}

guatiao_through_serde!(Document, Header, Line, Body, Stop, Trigger);
