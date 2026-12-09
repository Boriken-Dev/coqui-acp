# `coqui-acp-gateway`

An account provider for gateways and proxies in front of models. An `api-gateway` account holds
an address, a key, and the standards the gateway speaks. Each standard can have an endpoint and
credential key of its own.

A host registers `coqui_acp_gateway::library` and reads the account's standards and overrides
through `coqui_acp_api::AccountStandards`. The provider makes the account with a sealed key form
and lists models using the OpenAI or Anthropic API.

[API header](AGENTS.md) · [Changelog](../../CHANGELOG.md)
