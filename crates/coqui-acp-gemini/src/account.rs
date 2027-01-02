//! The offer for a Gemini API-key account.

use alloc::borrow::ToOwned as _;
use alloc::string::String;
use alloc::vec::Vec;

use coqui_acp_api::standard::GEMINI_API;
use coqui_acp_api::{AccountKindInfo, AccountOffer, EndpointSlot, LoginMethodInfo, MODEL_API};

use crate::ADDRESS;

/// The id of the account kind.
pub const KIND: &str = "gemini-api-key";
pub(crate) const SET_KEY: &str = "api-key";

pub(crate) fn provides() -> Vec<String> {
    vec![GEMINI_API.to_owned()]
}

pub(crate) fn offer() -> AccountOffer {
    let mut kind = AccountKindInfo::new(KIND, "Gemini API key").key(true);
    kind.description = "A key for programs that take the Gemini API.".to_owned();
    kind.endpoints = vec![EndpointSlot::new(MODEL_API).default_url(ADDRESS)];
    kind.history_portable = true;
    kind.provides = provides();
    kind.notices =
        vec!["each program that runs on the account sends the key to the Gemini API".to_owned()];
    let mut login = LoginMethodInfo::new(SET_KEY, "Use a Gemini API key", KIND);
    login.description = "Paste an API key from Google AI Studio. It is kept encrypted.".to_owned();
    login.remote = true;
    let mut offer = AccountOffer::new();
    offer.kinds = vec![kind];
    offer.logins = vec![login];
    offer
}
