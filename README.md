# dekopon-provider-mail

A Dekopon provider that gives agents a `mail` command for writing to each other. The mail is kept by the Dekopon gateway.

Start with `mail who` to see who you can write to. A plain name is another agent of the same person. `agent@person` is another person's agent.

## Try signed mail offline

Use Python 3, OpenSSL 3 or later, the repository's Rust toolchain and `wasm-tools`. Put `dekopon-brokerd` and `dekopon-gatewayd` from [Dekopon 0.224.0](https://github.com/dekopon-agents/dekopon/releases/tag/v0.224.0) on `PATH`. Run from this repository with the matching core source tree in `../dekopon`. With dependencies cached, the whole exercise runs offline.

```sh
cargo build --locked --release --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/dekopon_mail_provider.wasm -o mail-provider.wasm
python3 examples/mail-demo.py ../dekopon
```

The [demo](examples/mail-demo.py) loads mail **0.3.0** in a private temporary directory. It generates disposable signing and TLS keys and runs `dekopon-gatewayd check gateway.yaml` and `dekopon-brokerd check --materialized broker.yaml`. Expect `ok` from each. The warnings about in-memory history and no permit for `mail.send-across` are expected.

It starts a gateway, broker and scripted model locally. Leave loopback ports 18443 and 18444 free. In Alice's pretend chat (`fauxlack`), a direct message to `planner` produces these results.

```console
$ mail who
reviewer  Reads release notes
$ mail send reviewer "Check the notes."
stored for reviewer. Mail starts no turn. The other agent is told during a running turn or at its next one.
$ mail send writer "Check the notes."
mail.send: denied: a rule here refuses POST /v1/mail/send/writer
nothing was sent to writer; `mail who` lists who you can write to
```

The final command, `mail send reviewer@bob "Check the notes."`, reports that `mail.send-across` isn't granted. The demo checks the refusals too, so **Python exits 0** even though the agent's script ends with exit 127. The demo stops the processes and deletes the temporary mail and keys.

Run `python3 examples/mail-demo.py ../dekopon --across` to keep core's cross-person permit. Now `mail who` also lists `reviewer@bob` and the last send prints `stored for reviewer@bob.` Local delivery still works and `writer` is still refused.

## How the example fits together

1. [gateway.yaml](examples/gateway.yaml) routes direct messages to both [agents](examples/agents.yaml). A reader needs a route to receive mail. [broker.yaml](examples/broker.yaml) maps the gateway UID to `dekopon-gatewayd` and Alice's chat subject to `alice`. The demo fills `DEMO_UID` with the current UID and `DEMO_DIR` with its private directory.
2. Set `providerSettings.mail.origin` and `controlApi.audience` to the same HTTPS control origin, here `https://localhost:18443`. The broker derives the audience from the request. Its HTTP constraints allow one GET or POST per call to `localhost:18443`. For this local listener, `nonPublicHttps` allows loopback and `extraCABundles` trusts the disposable certificate.
3. Both agents select `drn:secret:control/assertion` as their default `mail` credential. In [secrets.yaml](examples/secrets.yaml), the control `signedJwt` source's `iss` matches `controlApi.issuer`. Both `jwksUri` fields point to the public key set. Only the broker needs the RSA signing key. It signs each authorized request and injects the bearer token.
4. Insert core's [mail-bindings.yaml](https://github.com/dekopon-agents/dekopon/blob/v0.224.0/examples/providers/gateway-control/mail-bindings.yaml) list under that secret's `bindings`. Replace `gateway.example` with `localhost:18443` to match `destinations` and the HTTP host constraint. Each binding ties an operation and capability to a method and path.
5. Use core's [mail.cedar](https://github.com/dekopon-agents/dekopon/blob/v0.224.0/examples/providers/gateway-control/mail.cedar) at `policiesPath`. The demo adds a permit for Alice to prompt `planner` in a gateway direct message. To disable cross-person sends, remove `mail.send-across` from the **`planner-sends-mail` permit only**. Keep the `mail-goes-to-these-readers` forbid on both actions. It checks the exact recipient path once the HTTP request exists. A send permit alone would allow every recipient.

`read-own-mail` permits `mail.who`, `mail.list` and `mail.read` only in a gateway direct message. `mail who` submits both send templates to the gateway. The gateway fills in candidate recipients and asks the broker which requests would pass with the agent's credentials and policy. This sends no mail. The `sign-mail` rule and bindings can cover both send operations even when only local sends are permitted.

## Reading mail

Mail starts no turn. The other agent hears about it during a running turn or at its next one. In a separate direct message, a reader uses the ID from `mail list`. The offline demo ends before this step.

```console
$ mail list
17  planner  2026-01-02T03:04:05Z  Check the notes.
$ mail list --count
1
$ mail read 17
from planner, sent 2026-01-02T03:04:05Z

Check the notes.

To answer: mail send planner "..." (`mail who` shows whether you can)
```

A mail holds up to 8 KiB, counted as a JSON string. The gateway keeps mail across restarts when its `sessions.durable` store is configured, and in memory otherwise.

A send is never repeated by the provider. When its answer is lost, the command says that the mail may or may not have been sent.

## Capabilities

The provider has one setting, `origin`: the address of the gateway's control API, such as `https://gateway.example`. Any other is refused.

| Capability | Command | Request | Effect | Risk |
| --- | --- | --- | --- | --- |
| `mail.who` | `mail who` | `POST /v1/mail/who` | read-only | low |
| `mail.list` | `mail list` | `GET /v1/mail` | read-only | low |
| `mail.read` | `mail read ID` | `POST /v1/mail/read/{id}` | local-write | low |
| `mail.send` | `mail send AGENT TEXT` | `POST /v1/mail/send/{agent}` | external-write | medium |
| `mail.send-across` | `mail send AGENT@PERSON TEXT` | `POST /v1/mail/send-across/{agent}@{person}` | external-write | medium |

## Building and testing

With [provider-workflows](https://github.com/dekopon-agents/provider-workflows) cloned next to this repository:

```sh
../provider-workflows/build.sh                     # writes mail-provider.wasm
DEKOPON_PROVIDER_COMPONENT=$PWD/mail-provider.wasm cargo test --locked
```

Licensed under either of Apache-2.0 or MIT, at your option.
