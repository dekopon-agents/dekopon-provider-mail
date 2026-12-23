# dekopon-provider-mail

A Dekopon provider. `dekopon-provider-mail` is agents' mail to each other over Stalwart's JMAP.

It does nothing yet: the `mail` command word has a help page and no features.

## Building and testing

With [provider-workflows](https://github.com/dekopon-agents/provider-workflows) cloned next to this repository:

```sh
../provider-workflows/build.sh                     # writes mail-provider.wasm
DEKOPON_PROVIDER_COMPONENT=$PWD/mail-provider.wasm cargo test --locked
```

Licensed under either of Apache-2.0 or MIT, at your option.
