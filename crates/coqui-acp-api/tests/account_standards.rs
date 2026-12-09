//! Hosts read the account's standards and overrides from the properties marked by its kind.

use coqui_acp_api::guatiao::{FromValue, Map, Value};
use coqui_acp_api::{AccountKindInfo, AccountStandards};
use serde_json::json;

fn value(json: serde_json::Value) -> Value {
    guatiao_serde::from_serde(json).expect("Guatiao value")
}

fn settings(json: serde_json::Value) -> Map {
    Map::from_value(&value(json)).expect("settings map")
}

fn kind() -> AccountKindInfo {
    let mut kind = AccountKindInfo::new("proxy", "Proxy").provides(["default-api"]);
    kind.settings = value(json!({
        "type": "object",
        "properties": {
            "ignored": {"type": "array", "x-provides": false},
            "speaks": {"type": "array", "x-provides": true},
            "routes": {"type": "object", "x-by-standard": true},
            "variable": {"type": "string", "x-provides-by-value": {"VAR": ["other-api"]}}
        }
    }));
    kind
}

#[test]
fn the_marked_list_replaces_the_kinds_standards_in_the_order_the_account_names() {
    let kind = kind();
    let reader = AccountStandards::new(&kind);
    assert_eq!(reader.list_key(), Some("speaks"));
    let account = settings(json!({
        "speaks": ["anthropic-api", 3, "OpenAI", "openai-api", "anthropic-api"],
        "variable": "VAR"
    }));
    assert_eq!(
        reader.provided(Some(&account)),
        ["anthropic-api", "openai-api"]
    );
    assert_eq!(reader.provided(None), ["default-api"]);
    for list in [json!([]), json!("openai-api"), json!(null)] {
        assert!(
            reader
                .provided(Some(&settings(json!({"speaks": list}))))
                .is_empty()
        );
    }
}

#[test]
fn the_value_of_a_setting_can_still_select_standards() {
    let mut kind = kind();
    kind.settings = value(json!({
        "type": "object",
        "properties": {
            "variable": {"type": "string", "x-provides-by-value": {"VAR": ["one-api", "one-api", "Bad"]}}
        }
    }));
    let reader = AccountStandards::new(&kind);
    assert_eq!(reader.by_value().expect("by value").0, "variable");
    assert_eq!(
        reader.provided(Some(&settings(json!({"variable": "VAR"})))),
        ["one-api"]
    );
    assert_eq!(
        reader.provided(Some(&settings(json!({"variable": "OTHER"})))),
        ["default-api"]
    );
}

#[test]
fn the_marked_overrides_supply_each_standards_model_endpoint_and_credential_key() {
    let kind = kind();
    let reader = AccountStandards::new(&kind);
    assert_eq!(reader.by_standard_key(), Some("routes"));
    let account = settings(json!({
        "routes": {
            "anthropic-api": {"base_url": "https://gateway.invalid/messages", "credential": "auth_token"},
            "openai-api": {"base_url": "", "credential": "api_key"},
            "other-api": {"base_url": false, "credential": "custom_key"}
        }
    }));
    let anthropic = reader.applied_as(Some(&account), "anthropic-api");
    assert_eq!(
        anthropic.base_url.as_deref(),
        Some("https://gateway.invalid/messages")
    );
    assert_eq!(anthropic.credential.as_deref(), Some("auth_token"));
    let openai = reader.applied_as(Some(&account), "openai-api");
    assert!(openai.base_url.is_none());
    assert_eq!(openai.credential.as_deref(), Some("api_key"));
    let other = reader.applied_as(Some(&account), "other-api");
    assert!(other.base_url.is_none());
    assert_eq!(other.credential.as_deref(), Some("custom_key"));
    assert_eq!(
        reader.applied_as(Some(&account), "missing-api"),
        Default::default()
    );
}
