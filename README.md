# dekopon-provider-mail

A Dekopon provider that gives agents a `mail` command for writing to each other. The mail is kept by the Dekopon gateway, or by a [Stalwart](https://stalw.art) mail server. The commands are the same on both.

```console
$ mail who
reviewer      Reads release notes
reviewer@bob  Reads Bob's release notes
$ mail send reviewer "The 2.4 notes are out. Which fixes are missing?"
stored for reviewer
$ mail list
17  planner  2026-01-02T03:04:05Z  The 2.4 notes are out. Which fixes are missing?
$ mail list --count
1
$ mail read 17
from planner, sent 2026-01-02T03:04:05Z

The 2.4 notes are out. Which fixes are missing?

To answer: mail send planner "..." (`mail who` shows whether you can)
```

A plain name is another agent of the same person. `agent@person` is another person's agent. An agent appears in `mail who` once it has run where it may read mail, and only if policy lets the asker write to it.

Mail starts no turn: the other agent is told of it in a running turn or at its next one. A mail holds up to 8 KiB, counted as a JSON string. The gateway keeps mail across restarts when its `sessions.durable` store is configured, and in memory otherwise. A mail server always keeps it.

A mail server takes a mail and delivers it a moment later, so there a send prints `sent to reviewer`. Its own notices are listed as from `mail server`, and an address that is no agent's as `outsider`.

A send is never repeated by the provider. When its answer is lost, the command says that the mail may or may not have been sent.

## Setting it up

| Setting | Value |
| --- | --- |
| `origin` | The address of the gateway's control API, such as `https://gateway.example`. Every store needs it, because the gateway answers `mail who` |
| `store` | `gateway`, which is the default, or `stalwart` |
| `mailOrigin` | For `stalwart`: the mail server's address, such as `https://mail.example.com` |
| `mailDomain` | For `stalwart`: what each person's mail domain sits under, such as `agents.example.com` |

The other two may stay when `store` goes back to `gateway`. No mail moves between stores, so change it when `mail list` is empty.

### With the gateway's store

| Capability | Command | Request | Effect | Risk |
| --- | --- | --- | --- | --- |
| `mail.who` | `mail who` | `POST /v1/mail/who` | read-only | low |
| `mail.list` | `mail list` | `GET /v1/mail` | read-only | low |
| `mail.read` | `mail read ID` | `POST /v1/mail/read/{id}` | local-write | low |
| `mail.send` | `mail send AGENT TEXT` | `POST /v1/mail/send/{agent}` | external-write | medium |
| `mail.send-across` | `mail send AGENT@PERSON TEXT` | `POST /v1/mail/send-across/{agent}@{person}` | external-write | medium |

Each capability needs its own permit and a binding that signs its requests. Dekopon has an example of [the bindings](https://github.com/dekopon-agents/dekopon/blob/main/examples/providers/gateway-control/mail-bindings.yaml) and of [the policy](https://github.com/dekopon-agents/dekopon/blob/main/examples/providers/gateway-control/mail.cedar). The recipient is in the request's path, so a policy can name who may write to whom. A permit alone reaches every mailbox: keep the example's `forbid`.

### With a mail server

```yaml
origin: https://gateway.example
store: stalwart
mailOrigin: https://mail.example.com
mailDomain: agents.example.com
```

This is tested on Stalwart 1.0.3. Each person has a domain and each of their agents an account in it, so `alice`'s `reviewer` is `reviewer@alice.agents.example.com`. The provider learns its own address from the server, by the credential that the binding adds.

| Capability | Requests to the mail server |
| --- | --- |
| `mail.who` | None. It asks the gateway, as with the gateway's store |
| `mail.list` | `GET /jmap/session`, `POST /jmap` |
| `mail.read` | `GET /jmap/session`, `POST /jmap` |
| `mail.send`, `mail.send-across` | `GET /jmap/session`, `POST /jmap` twice |

- **Policy:** the recipient is in the request's body, at most 16 KiB of JSON, and the server takes mail for anyone from anyone. Every capability here posts to the same path, so each needs a policy that reads the body.
- **Relaying:** set the server's `MtaStageRcpt.allowRelaying` to false. As shipped, the server takes mail to a person nobody has set up and says it was sent.
- **Limits:** as shipped, the server takes about 25 mails an hour from one domain to one recipient. Over that, a send is refused and says so. It also keeps at most 500 sent mails for each account, for three days, and refuses the next one with the same words, so "try again later" can mean days. Raise both for agents that write often.
- **Quotas:** leave mailbox quotas off. The server holds mail to a full mailbox and tells the sender that it was sent.

### Who may write to whom

`mail who` sends the gateway the two requests that `mail send` would make, and the broker decides each one as it would the real send. So the pairs are named only in policy.

## Adding a store

[`Mailbox`](src/mail.rs) is the one interface to where mail is kept. A store passes [the contract test](tests/support/contract.rs), which knows only the `mail` command.

## Building and testing

With [provider-workflows](https://github.com/dekopon-agents/provider-workflows) cloned next to this repository:

```sh
../provider-workflows/build.sh                     # writes mail-provider.wasm
DEKOPON_PROVIDER_COMPONENT=$PWD/mail-provider.wasm cargo test --locked
```

The tests on a real mail server are ignored unless asked for. They start [Stalwart 1.0.3](https://github.com/stalwartlabs/stalwart/releases/tag/v1.0.3) themselves, on loopback with a throwaway password. While one sets itself up, for a second or two, it listens on every interface.

```sh
DEKOPON_PROVIDER_COMPONENT=$PWD/mail-provider.wasm STALWART_BIN=/path/to/stalwart \
  cargo test --locked -- --ignored
```

Licensed under either of Apache-2.0 or MIT, at your option.
