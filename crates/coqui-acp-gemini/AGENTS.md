# `coqui-acp-gemini` API header

Gemini API-key accounts for hosts that load coqui-acp providers. MSRV Rust 1.89. Depends on
`coqui-acp-api` with feature `service`.

```rust
pub const LIBRARY: &str = "coqui-acp-gemini";
pub const KIND: &str = "gemini-api-key";
pub const ADDRESS: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const CREDENTIAL: &str = "api_key";
pub fn library(host: guatiao::library::Host) -> Option<guatiao::library::LibraryParts>;
pub struct GeminiAccounts; // AccountProvider, id "gemini_api_accounts"
```

`gemini-api-key` provides `gemini-api`, supports portable history, marks itself as a key and has no settings.
The `api-key` method prompts for `api_key` through a secret form and stores it as a credential.
Sign-in makes no network call.

Models use `GET /v1beta/models` with the key in `x-goog-api-key`, page after page, and keep those that generate
content. A failure, an empty list and a list with no such model are an unknown listing with a reason. The Gemini API
reports no limits for a key, so usage is unsupported, as are renewing, watching and checking a program's sign-in.
