//! The service client uses the HTTP configuration and route supplied by the host hook.
#![cfg(feature = "service")]

use coqui_acp_api::{reader, service::http};
use serde_json::json;

#[test]
fn service_requests_use_the_hosts_factory_with_bounded_non_redirecting_http() {
    reader::install_agent(|config| {
        assert_eq!(config.max_redirects(), 0);
        assert_eq!(config.timeouts().global, Some(http::WAIT));
        assert!(!config.http_status_as_error());
        Err("route unavailable".to_owned())
    })
    .expect("the factory is installed once");

    let url = "http://127.0.0.1:1";
    for reply in [
        http::get_json(url, Some("test-key")),
        http::post_json(url, &json!({})),
        http::post_form(url, &[]),
    ] {
        assert!(matches!(reply, Err(http::Error::NetworkSetup(_))));
    }
}
