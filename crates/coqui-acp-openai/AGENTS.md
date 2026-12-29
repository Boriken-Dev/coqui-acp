# `coqui-acp-openai` API header

OpenAI API-key accounts for hosts that load coqui-acp providers. MSRV Rust 1.89. Depends on
`coqui-acp-api` with feature `service`.

```rust
pub const LIBRARY: &str = "coqui-acp-openai";
pub const KIND: &str = "openai-api-key";
pub const ADDRESS: &str = "https://api.openai.com/v1";
pub const CREDENTIAL: &str = "api_key";
pub fn library(host: guatiao::library::Host) -> Option<guatiao::library::LibraryParts>;
pub struct OpenAiAccounts; // AccountProvider, id "openai_accounts"
```

`openai-api-key` provides `openai-api`, supports portable history, and marks itself as a key.
The `api-key` method prompts for `api_key` through a secret form and stores it as a credential.
It accepts the optional `base_url` setting for `model_api`. Sign-in makes no network call.

Models use `GET /v1/models` with bearer authorization and return an unknown listing with a reason
on failure, an empty list and a list with no entry that has an id included. Usage reads rate-limit headers and the budget at a custom gateway's `/key/info` when
available. Renewing, watching and checking a program's sign-in are unsupported.
