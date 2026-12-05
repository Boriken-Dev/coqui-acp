# coqui-acp-openwebui

An account provider for an [Open WebUI](https://openwebui.com) server: one account kind that provides the OpenAI Chat Completions and
Anthropic Messages APIs at the server's `/api` to Claude Code and to every other program that takes either, on the person's own account.

A person makes the account with a key from Open WebUI, or by signing in with an email and password or through LDAP, which reads (or, when
the account has none, makes) the account's key and keeps that instead of the password. The account lists the models the person may use and
reports the token totals the server keeps for them.
Register `library` to offer it to a host. Enable `standin` to use the loopback Open WebUI in a host's tests. Every export is listed in [`AGENTS.md`](AGENTS.md).

## Development

```sh
cargo test -p coqui-acp-openwebui --all-features
```

## License

MPL-2.0; see [LICENSE](../../LICENSE).
