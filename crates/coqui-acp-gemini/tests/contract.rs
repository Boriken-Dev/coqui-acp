//! The account contract and the model list against deterministic HTTP responses.
use coqui_acp_api::contract::AccountContract;
use coqui_acp_api::guatiao::library::ProviderError;
use coqui_acp_api::reader::{install_agent, ureq};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountLoss, AccountModelsQuery, AccountProvider as _,
};
use coqui_acp_api::{AccountRenewal, Credentials, ModelListing, ProcessSpawner as _};
use coqui_acp_gemini::{CREDENTIAL, GeminiAccounts, KIND};
use coqui_acp_harness::LocalSpawner;

const REFUSED: &str = "a-refused-key";

struct Keeper;

impl AccountKeeper for Keeper {
    fn renewed(&self, _: AccountRenewal) -> Result<(), ProviderError> {
        panic!("the key cannot renew");
    }

    fn lost(&self, _: AccountLoss) -> Result<(), ProviderError> {
        panic!("reading the listing does not discard the key");
    }
}

fn listing(key: &str) -> ModelListing {
    let grant =
        AccountGrant::new("id-one", KIND).credentials(Credentials::from_iter([(CREDENTIAL, key)]));
    GeminiAccounts
        .models(
            AccountModelsQuery::new(grant),
            LocalSpawner::new().into_object(),
            Keeper.into_object(),
        )
        .expect("a listing")
}

// One test: a test binary takes one agent factory.
#[test]
fn the_contract_holds_and_the_pages_of_the_model_list_are_read() {
    install_agent(|_| {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .middleware(api_response)
            .build()
            .into();
        Ok(agent)
    })
    .expect("the only factory in this test binary");

    if let Err(failures) = AccountContract::new("Gemini API key").run(&GeminiAccounts) {
        panic!("{failures}");
    }

    let listed = listing("a-key");
    let rows: Vec<_> = listed
        .models
        .iter()
        .map(|model| (model.id.as_str(), model.name.as_deref()))
        .collect();
    assert_eq!(rows, [("gemini-a", Some("Gemini A")), ("gemini-b", None)]);

    let refused = listing(REFUSED);
    assert!(refused.models.is_empty());
    let why = refused.unknown_because.expect("a reason");
    assert!(why.contains("refused the key (status 400)"), "{why}");
}

fn api_response(
    request: ureq::http::Request<ureq::SendBody>,
    _: ureq::middleware::MiddlewareNext<'_>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let uri = request.uri();
    assert_eq!(uri.host(), Some("generativelanguage.googleapis.com"));
    assert_eq!(uri.path(), "/v1beta/models");
    let key = request.headers().get("x-goog-api-key").expect("the key");
    let (status, body) = if key == REFUSED {
        (
            400,
            r#"{"error":{"code":400,"message":"API key not valid."}}"#,
        )
    } else if uri
        .query()
        .is_some_and(|query| query.ends_with("&pageToken=two"))
    {
        (
            200,
            r#"{"models":[{"name":"models/gemini-b","supportedGenerationMethods":["generateContent"]}]}"#,
        )
    } else {
        (
            200,
            r#"{"models":[{"name":"models/gemini-a","displayName":"Gemini A","inputTokenLimit":1000,"outputTokenLimit":100,"supportedGenerationMethods":["generateContent","countTokens"]},{"name":"models/embed","supportedGenerationMethods":["embedContent"]}],"nextPageToken":"two"}"#,
        )
    };
    Ok(ureq::http::Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(ureq::Body::builder().data(body))
        .expect("valid response"))
}
