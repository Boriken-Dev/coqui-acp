# coqui-acp-litellm

An account provider for a LiteLLM proxy: one account kind that provides the OpenAI API and the Anthropic Messages API on one address with
one virtual key, so Codex, Claude Code and any other program that takes either runs on the same account and counts against the same
budget.

A person makes the account by signing in through the proxy's own SSO (their browser, the key handed back to an address on this
computer) or by setting a key they were given. The account lists the proxy's models and reports the key's budget and limits.
Register `library` to offer it to a host. Enable `standin` to use the loopback proxy in a host’s tests.
Every export is listed in [`AGENTS.md`](AGENTS.md).

## Development

```sh
cargo test -p coqui-acp-litellm --all-features
```

## License

MPL-2.0; see [LICENSE](../../LICENSE).
