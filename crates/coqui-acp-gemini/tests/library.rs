//! Library registration and account metadata.
use coqui_acp_api::AccountProvider;
use coqui_acp_api::guatiao::library::Registry;
use coqui_acp_gemini::{KIND, LIBRARY, library};

#[test]
fn the_library_offers_the_provider() {
    let mut registry = Registry::new("test", env!("CARGO_PKG_VERSION"));
    let loading = registry
        .register_local(LIBRARY, library)
        .expect("registers");
    assert!(loading.loaded().is_some(), "accepted");
    let accounts = registry
        .offer::<dyn AccountProvider>("gemini_api_accounts")
        .expect("offered")
        .expect("valid offer")
        .shared()
        .expect("a shared provider");
    let offer = accounts.offers().expect("account offer");
    let kind = offer.kind(KIND).expect("Gemini API-key kind");
    assert_eq!(kind.provides, [coqui_acp_api::standard::GEMINI_API]);
    assert!(kind.history_portable && kind.key);
    assert!(!kind.renews && !kind.rotates && !kind.state_dir);
    assert!(offer.usage.is_empty());
    assert_eq!(offer.logins.len(), 1);
    assert_eq!(offer.logins[0].id, "api-key");
    assert_eq!(offer.logins[0].produces, KIND);
}
