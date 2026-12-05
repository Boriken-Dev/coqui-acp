//! The account contract against deterministic HTTP responses.
use coqui_acp_api::contract::AccountContract;
use coqui_acp_api::reader::{install_agent, ureq};
use coqui_acp_openwebui::OpenWebUiAccounts;
use serde_json::json;

#[test]
fn the_open_webui_provider_passes_the_account_contract() {
    install_agent(|_| {
        let agent = ureq::Agent::config_builder()
            .middleware(server)
            .build()
            .into();
        Ok(agent)
    })
    .expect("the only factory in this test binary");

    if let Err(failures) = AccountContract::new("Open WebUI").run(&OpenWebUiAccounts) {
        panic!("{failures}");
    }
}

fn server(
    request: ureq::http::Request<ureq::SendBody>,
    _: ureq::middleware::MiddlewareNext<'_>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let body = match request.uri().path() {
        "/api/config" => json!({"features": {"enable_login_form": true, "enable_ldap": true}}),
        "/api/v1/auths/signin" | "/api/v1/auths/ldap" => {
            json!({"token": "session-token", "token_type": "Bearer", "expires_at": null})
        }
        "/api/v1/auths/api_key" => json!({"api_key": "sk-from-the-server"}),
        "/api/models" => json!({"data": [{"id": "test-model"}]}),
        "/api/v1/users/usage" => json!({"totals": {"lifetime_tokens": 3}, "top_models": []}),
        other => panic!("a request the provider has no reason to make: {other}"),
    };
    Ok(ureq::http::Response::builder()
        .header("content-type", "application/json")
        .body(ureq::Body::builder().data(body.to_string().into_bytes()))
        .expect("valid response"))
}
