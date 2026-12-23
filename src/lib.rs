use dekopon_provider_sdk::provider::{Capability, Proposal, Provider, Stdout, Usage};
use dekopon_provider_sdk::{EffectKind, RiskLevel};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;

pub struct MailProvider;

/// The SDK needs at least one capability. No command line proposes this one.
pub struct Noop;

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoopInput {}

#[derive(clap::Parser)]
#[command(name = "mail", version, about = "This command does nothing yet")]
pub struct Args {}

impl Provider for MailProvider {
    const ID: &'static str = "mail";
    const COMMAND_WORDS: &'static [&'static str] = &["mail"];
    const DESCRIPTION: &'static str =
        "Mail between Dekopon agents over Stalwart's JMAP. Does nothing yet";
    type Args = Args;
    type Capabilities = (Noop,);

    fn propose(Args {}: Self::Args, _stdin_piped: bool) -> Result<Proposal<Self>, Usage> {
        Err(Usage::new("mail does nothing yet"))
    }
}

impl Capability for Noop {
    type Provider = MailProvider;
    const NAME: &'static str = "noop";
    const DESCRIPTION: &'static str = "Does nothing";
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = NoopInput;
    type Needs = ();
    type Error = Infallible;

    fn run(_input: Self::Input, _needs: Self::Needs, _out: &mut Stdout) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[allow(unsafe_code)]
mod export {
    dekopon_provider_sdk::export!(super::MailProvider);
}
