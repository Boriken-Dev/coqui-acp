//! The account contract with deterministic proxy responses and a loopback browser callback.
use coqui_acp_api::OpenUrl;
use coqui_acp_api::contract::AccountContract;
use coqui_acp_api::guatiao::library::ProviderError;
use coqui_acp_api::reader::{install_agent, ureq};
use coqui_acp_litellm::LiteLlmAccounts;
use coqui_acp_litellm::sso::DISCOVERY;
use coqui_acp_litellm::standin::{get, query_of};

#[test]
fn the_litellm_provider_passes_the_account_contract() {
    install_agent(|_| {
        Ok(ureq::Agent::config_builder()
            .middleware(api_response)
            .build()
            .into())
    })
    .expect("the only factory in this test binary");

    if let Err(failures) = AccountContract::new("LiteLLM")
        .browser(complete_sign_in)
        .run(&LiteLlmAccounts)
    {
        panic!("{failures}");
    }
}

fn complete_sign_in(open: &OpenUrl) -> Result<(), ProviderError> {
    let query = query_of(&open.url);
    let redirect = &query["redirect_uri"];
    let state = &query["state"];
    let callback = format!("{redirect}?code=contract-code&state={state}");
    std::thread::spawn(move || assert_eq!(get(&callback).0, 200));
    Ok(())
}

fn api_response(
    request: ureq::http::Request<ureq::SendBody>,
    _: ureq::middleware::MiddlewareNext<'_>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    assert_eq!(request.uri().host(), Some("example.invalid"));
    let (status, body): (u16, &[u8]) = match request.uri().path() {
        DISCOVERY => (200, br#"{"resource":"https://example.invalid"}"#),
        "/register" => (201, br#"{"client_id":"contract-client"}"#),
        "/token" => (
            200,
            br#"{"access_token":"test-key","refresh_token":"test-refresh","expires_in":60}"#,
        ),
        "/v1/models" => (200, br#"{"data":[{"id":"test-model"}]}"#),
        "/model/info" => (
            200,
            br#"{"data":[{"model_name":"test-model","model_info":{"mode":"chat"}}]}"#,
        ),
        "/key/info" => (200, br#"{"info":{"spend":1,"max_budget":10}}"#),
        path => panic!("unexpected path {path}"),
    };
    Ok(ureq::http::Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(ureq::Body::builder().data(body))
        .expect("valid response"))
}
