//! The account contract against deterministic HTTP responses.
use coqui_acp_api::contract::AccountContract;
use coqui_acp_api::reader::{install_agent, ureq};
use coqui_acp_gateway::ApiGatewayAccounts;

#[test]
fn the_gateway_provider_passes_the_account_contract() {
    install_agent(|_| {
        let agent = ureq::Agent::config_builder()
            .middleware(models)
            .build()
            .into();
        Ok(agent)
    })
    .expect("the only factory in this test binary");

    if let Err(failures) = AccountContract::new("API gateway").run(&ApiGatewayAccounts) {
        panic!("{failures}");
    }
}

fn models(
    request: ureq::http::Request<ureq::SendBody>,
    _: ureq::middleware::MiddlewareNext<'_>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    assert_eq!(request.uri().host(), Some("example.invalid"));
    assert_eq!(request.uri().path(), "/v1/models");
    assert!(request.headers().contains_key("authorization"));
    Ok(ureq::http::Response::builder()
        .header("content-type", "application/json")
        .body(ureq::Body::builder().data(br#"{"data":[{"id":"test-model"}]}"#))
        .expect("valid response"))
}
