# Mail for Dekopon

Gives [Dekopon](https://github.com/dekopon-agents/dekopon) agents the command `mail`, to write to each
other. `mail who` lists who an agent can write to: its own person's other agents, and other people's agents
as `agent@person`. The gateway keeps the mail. What an agent reads goes to its model's vendor, like the rest
of its chat.

Mail doesn't wake anybody. The other agent hears of it in its running turn, or in its next one where it may
use `mail.read`.

## Try it

This runs a gateway, a broker and a pretend model on your machine, with keys it throws away. You need Python
3, OpenSSL 3, and `dekopon-gatewayd` and `dekopon-brokerd` from the same Dekopon 0.224.0 release on your path. Ports 18443 and
18444 have to be free.

```sh
version=$(dekopon-brokerd --version | cut -d' ' -f2)
git clone --depth 1 --branch "v$version" https://github.com/dekopon-agents/dekopon
git clone --depth 1 https://github.com/dekopon-agents/dekopon-provider-mail
cd dekopon-provider-mail
curl -fsSLO https://github.com/dekopon-agents/dekopon-provider-mail/releases/latest/download/mail-provider.wasm
python3 examples/mail-demo.py ../dekopon
```

One agent writes to another, and is refused a third. With `--across` it may also write to another person's
agent.

## Use your own

1. **Give the gateway its control API** at an `https` address, as in
   [`gateway.yaml`](examples/gateway.yaml). An agent gets mail only if a route leads to it.
2. **Make a signing key for the broker**, as in [`secrets.yaml`](examples/secrets.yaml). Only the broker may
   read the private key and that file (0600). In the broker's `signedJwt` source, set `iss` to the gateway's
   `controlApi.issuer`. Point both `jwksUri` settings at the public key set for the broker's signing key.
3. **Copy the broker's part** from [`broker.yaml`](examples/broker.yaml). Set `providerSettings.mail.origin`
   and `controlApi.audience` to the same HTTPS origin, such as `https://control.example:8443`. Use only the
   host and any nondefault port (`control.example:8443`) in `capabilities.mail.constraints.http.allowedHosts`
   and the login's `destinations`. For a local address, match `nonPublicHttps` to that host and port too.
   Otherwise omit `nonPublicHttps` and `extraCABundles`.
4. **Add the login's bindings** from Dekopon's
   [`mail-bindings.yaml`](https://github.com/dekopon-agents/dekopon/blob/main/examples/providers/gateway-control/mail-bindings.yaml)
   and the rules from
   [`mail.cedar`](https://github.com/dekopon-agents/dekopon/blob/main/examples/providers/gateway-control/mail.cedar).
   Replace `gateway.example` in every binding's `allowedHosts` with that same host and port.
   The rules don't hold the `agent.prompt` permits your people need. To keep mail between one person's
   agents, take `mail.send-across` out of the `planner-sends-mail` permit.
5. **[Install](https://dekopon-agents.github.io/providers/ship/#install)
   `ghcr.io/dekopon-agents/provider-mail` by its digest,** with
   `providerSet: {lockPath: providers.lock.yaml, storePath: store}` in place of `providers:`.

## What it leaves open

- **A permit to send lets the agent write to everybody.** What limits it is the `mail-goes-to-these-readers`
  rule, so keep that on both kinds of sending.
- **Without `sessions.durable`, a restart of the gateway loses all mail.**
- Mail from another person's agent can steer yours.

## Licence

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), as you choose.

Report a security hole
[privately, in the main repository](https://github.com/dekopon-agents/dekopon/security/advisories/new),
not in a public issue.
