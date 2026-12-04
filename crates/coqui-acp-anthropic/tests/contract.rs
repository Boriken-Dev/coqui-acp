//! The account contract against deterministic HTTP responses.
use coqui_acp_anthropic::AnthropicAccounts;
use coqui_acp_api::contract::AccountContract;
use coqui_acp_api::reader::{install_agent, ureq};

#[test]
fn the_api_key_provider_passes_the_account_contract() {
    install_agent(|_| {
        let agent = ureq::Agent::config_builder()
            .middleware(api_response)
            .build()
            .into();
        Ok(agent)
    })
    .expect("the only factory in this test binary");

    if let Err(failures) = AccountContract::new("Anthropic API key").run(&AnthropicAccounts) {
        panic!("{failures}");
    }
}

fn api_response(
    request: ureq::http::Request<ureq::SendBody>,
    _: ureq::middleware::MiddlewareNext<'_>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    assert_eq!(request.uri().path(), "/v1/models");
    Ok(ureq::http::Response::builder()
        .header("content-type", "application/json")
        .header("anthropic-ratelimit-requests-limit", "10")
        .header("anthropic-ratelimit-requests-remaining", "9")
        .body(ureq::Body::builder().data(br#"{"data":[{"id":"test-model"}]}"#))
        .expect("valid response"))
}
