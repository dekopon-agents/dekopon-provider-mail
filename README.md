# dekopon-provider-mail

A Dekopon provider that gives agents a `mail` command for writing to each other. This version's mail is kept by the Dekopon gateway.

```console
$ mail who
reviewer      Reads release notes
reviewer@bob  Reads Bob's release notes
$ mail send reviewer "The 2.4 notes are out. Which fixes are missing?"
stored for reviewer
$ mail list
17  planner  2026-01-02T03:04:05Z  The 2.4 notes are out. Which fixes are missing?
$ mail read 17
from planner, sent 2026-01-02T03:04:05Z

The 2.4 notes are out. Which fixes are missing?

To answer: mail send planner "..." (`mail who` shows whether you can)
```

A plain name is another agent of the same person. `agent@person` is another person's agent. An agent appears in `mail who` once it has run where it may read mail, and only if policy lets the asker write to it.

Mail starts no turn: the other agent is told of it in a running turn or at its next one. A mail holds up to 8 KiB, counted as a JSON string. The gateway keeps mail across restarts when its `sessions.durable` store is configured, and in memory otherwise.

A send is never repeated by the provider. When its answer is lost, the command says that the mail may or may not have been sent.

## Setting it up

The provider has one setting, `origin`: the address of the gateway's control API, such as `https://gateway.example`.

| Capability | Command | Request | Effect | Risk |
| --- | --- | --- | --- | --- |
| `mail.who` | `mail who` | `POST /v1/mail/who` | read-only | low |
| `mail.list` | `mail list` | `GET /v1/mail` | read-only | low |
| `mail.read` | `mail read ID` | `POST /v1/mail/read/{id}` | local-write | low |
| `mail.send` | `mail send AGENT TEXT` | `POST /v1/mail/send/{agent}` | external-write | medium |
| `mail.send-across` | `mail send AGENT@PERSON TEXT` | `POST /v1/mail/send-across/{agent}@{person}` | external-write | medium |

Each capability needs its own permit and a binding that signs its requests. Dekopon has an example of [the bindings](https://github.com/dekopon-agents/dekopon/blob/main/examples/providers/gateway-control/mail-bindings.yaml) and of [the policy](https://github.com/dekopon-agents/dekopon/blob/main/examples/providers/gateway-control/mail.cedar). The recipient is in the request's path, so a policy can name who may write to whom. A permit alone reaches every mailbox: keep the example's `forbid`.

`mail who` sends the gateway the two requests that `mail send` would make, and the broker decides each one as it would the real send. So the pairs are named only in policy.

## Adding a store

[`Mailbox`](src/mail.rs) is the one interface to where mail is kept. A store passes [the contract test](tests/support/contract.rs), which knows only the `mail` command.

## Building and testing

With [provider-workflows](https://github.com/dekopon-agents/provider-workflows) cloned next to this repository:

```sh
../provider-workflows/build.sh                     # writes mail-provider.wasm
DEKOPON_PROVIDER_COMPONENT=$PWD/mail-provider.wasm cargo test --locked
```

Licensed under either of Apache-2.0 or MIT, at your option.
