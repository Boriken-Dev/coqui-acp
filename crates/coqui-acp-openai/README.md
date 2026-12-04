# coqui-acp-openai

An account provider for OpenAI API keys. It lists models and rate limits for the configured endpoint.
An optional gateway address can also supply the key's budget.

Register `library` to offer `openai_accounts` to a host. See [AGENTS.md](AGENTS.md) for the API.

## Development

```sh
cargo test -p coqui-acp-openai --all-features
```

## License

MPL-2.0. See [LICENSE](../../LICENSE).
