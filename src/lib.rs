mod mail;
mod who;

use std::{fmt, io};

use dekopon_core::{AgentId, PrincipalId};
use dekopon_provider_sdk::provider::{
    Capability, Code, Failure, Http, Proposal, Provider, Settings, Stdout, Usage, endpoint::Base,
};
use dekopon_provider_sdk::{EffectKind, RiskLevel};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use mail::{
    Correspondent, Gateway, LookError, Mailbox, Message, MessageId, ReadError, SendError, Sender,
    Sent, Stalwart, Text,
};

pub struct MailProvider;

const COSTS: &str = "\
Mail wakes nobody. The other agent sees it when somebody next talks to it, in minutes or in days, \
and its answer reaches you the same way. In return you get its own access and memory, and the \
mail survives restarts.
For an answer in this reply a subagent is quicker, with only the access you have.
You can write to every name `mail who` lists, even if this page says `mail.send` or \
`mail.send-across` isn't granted.";

const SENDING: &str = "\
The other agent doesn't know this conversation. Say what you need, what you already know and \
where the answer should go.
You can write to every name `mail who` lists, even if this page says `mail.send` or \
`mail.send-across` isn't granted.

Example: mail send reviewer \"The 2.4 notes are out. Which fixes are missing?\"";

#[derive(clap::Parser)]
#[command(name = "mail", version, about = MailProvider::DESCRIPTION, after_help = COSTS)]
pub struct Args {
    #[command(subcommand)]
    verb: Verb,
}

#[derive(clap::Subcommand)]
enum Verb {
    /// List who you can write to, and what each is for
    Who,
    /// Send mail to a name `mail who` lists
    #[command(after_help = SENDING)]
    Send {
        /// An agent, or agent@person for another person's
        name: Correspondent,
        /// The mail, in quotes, up to 8 KiB as a JSON string
        #[arg(allow_hyphen_values = true)]
        text: String,
    },
    /// List your unread mail with its IDs and first lines
    List {
        /// Print only how many mails are unread
        #[arg(long)]
        count: bool,
    },
    /// Print one mail and mark it read. Reading it again is safe
    Read {
        /// An ID from `mail list`
        id: MessageId,
    },
}

impl Provider for MailProvider {
    const ID: &'static str = "mail";
    const COMMAND_WORDS: &'static [&'static str] = &["mail"];
    const DESCRIPTION: &'static str = "Write to other agents, and read what they wrote to you";
    type Args = Args;
    type Capabilities = (Who, ListMail, ReadMail, SendMail, SendAcross);

    fn propose(args: Self::Args, stdin_piped: bool) -> Result<Proposal<Self>, Usage> {
        Ok(match args.verb {
            Verb::Who => Proposal::to::<Who>(Nothing {}),
            Verb::List { count } => Proposal::to::<ListMail>(ListInput { count }),
            Verb::Read { id } => Proposal::to::<ReadMail>(ReadInput { id }),
            Verb::Send { .. } if stdin_piped => {
                return Err(Usage::new(
                    "mail send reads no stdin; put the whole text in quotes after the name",
                ));
            }
            Verb::Send { name, text } => {
                let text =
                    Text::try_from(text).map_err(|invalid| Usage::new(invalid.to_string()))?;
                match name {
                    Correspondent::SamePerson(agent) => {
                        Proposal::to::<SendMail>(SendInput { agent, text })
                    }
                    Correspondent::Across(agent, person) => {
                        Proposal::to::<SendAcross>(SendAcrossInput {
                            agent,
                            person,
                            text,
                        })
                    }
                }
            }
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Endpoint {
    /// The gateway's control address, such as `https://gateway.example`. It answers `mail who`
    /// for every store.
    origin: Base,
    #[serde(default)]
    store: Store,
    /// The mail server's address, such as `https://mail.example`.
    mail_origin: Option<Base>,
    /// What each person's mail domain sits under: `alice`'s agents are at `alice.agents.example`
    /// when this is `agents.example`.
    mail_domain: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Store {
    #[default]
    Gateway,
    Stalwart,
}

/// The settings a store needs and was not given.
#[derive(Debug, Error)]
#[error("the provider's setting store: stalwart also needs {}", .0.join(" and "))]
pub struct Incomplete(Vec<&'static str>);

impl Endpoint {
    fn mailbox<'a>(&'a self, http: &'a Http) -> Result<Box<dyn Mailbox + 'a>, Incomplete> {
        match (&self.store, &self.mail_origin, &self.mail_domain) {
            (Store::Gateway, _, _) => Ok(Box::new(Gateway::new(http, &self.origin))),
            (Store::Stalwart, Some(origin), Some(domain)) => {
                Ok(Box::new(Stalwart::new(http, origin, domain)))
            }
            (Store::Stalwart, origin, domain) => Err(Incomplete(
                [
                    (origin.is_none(), "mailOrigin"),
                    (domain.is_none(), "mailDomain"),
                ]
                .into_iter()
                .filter_map(|(missing, name)| missing.then_some(name))
                .collect(),
            )),
        }
    }
}

type Needs = (Http, Settings<Endpoint>);

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    /// Print only how many mails are unread.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    count: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadInput {
    /// The mail's ID, as the listing shows it.
    #[schemars(with = "String")]
    id: MessageId,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendInput {
    /// Another agent of the same person.
    #[schemars(with = "String")]
    agent: AgentId,
    /// The mail, nonblank and at most 8 KiB as a JSON string.
    #[schemars(with = "String")]
    text: Text,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendAcrossInput {
    /// The other person's agent.
    #[schemars(with = "String")]
    agent: AgentId,
    /// The person that agent works for.
    #[schemars(with = "String")]
    person: PrincipalId,
    /// The mail, nonblank and at most 8 KiB as a JSON string.
    #[schemars(with = "String")]
    text: Text,
}

pub struct Who;

impl Capability for Who {
    type Provider = MailProvider;
    const NAME: &'static str = "who";
    const DESCRIPTION: &'static str = "List the agents this one may write to now";
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = Nothing;
    type Needs = Needs;
    type Error = Failed;

    fn run(_: Nothing, (http, settings): Needs, out: &mut Stdout) -> Result<(), Failed> {
        let endpoint = settings.into_inner();
        let mailbox = endpoint.mailbox(&http)?;
        let reachable = who::ask(&http, &endpoint.origin, &*mailbox).map_err(Failed::Who)?;
        print(out, &who::listing(&reachable))
    }
}

pub struct ListMail;

impl Capability for ListMail {
    type Provider = MailProvider;
    const NAME: &'static str = "list";
    const DESCRIPTION: &'static str = "List this agent's unread mail";
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = ListInput;
    type Needs = Needs;
    type Error = Failed;

    fn run(
        ListInput { count }: ListInput,
        (http, settings): Needs,
        out: &mut Stdout,
    ) -> Result<(), Failed> {
        let endpoint = settings.into_inner();
        let mailbox = endpoint.mailbox(&http)?;
        let text = if count {
            mailbox.count().map(|unread| format!("{unread}\n"))
        } else {
            mailbox.unread().map(|unread| mail::listing(&unread))
        };
        print(out, &text.map_err(Failed::List)?)
    }
}

pub struct ReadMail;

impl Capability for ReadMail {
    type Provider = MailProvider;
    const NAME: &'static str = "read";
    const DESCRIPTION: &'static str = "Read one of this agent's mails and mark it read";
    const EFFECT: EffectKind = EffectKind::LocalWrite;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = ReadInput;
    type Needs = Needs;
    type Error = Failed;

    fn run(
        ReadInput { id }: ReadInput,
        (http, settings): Needs,
        out: &mut Stdout,
    ) -> Result<(), Failed> {
        let endpoint = settings.into_inner();
        let Message { from, sent, text } = match endpoint.mailbox(&http)?.read(&id) {
            Ok(message) => message,
            Err(error) => return Err(Failed::Read(id, error)),
        };
        let answer = match &from {
            Sender::Agent(agent) => format!(
                "\nTo answer: mail send {agent} \"...\" (`mail who` shows whether you can)\n"
            ),
            Sender::MailServer | Sender::Outsider(_) => String::new(),
        };
        print(
            out,
            &format!("from {from}, sent {sent}\n\n{text}\n{answer}"),
        )
    }
}

pub struct SendMail;

impl Capability for SendMail {
    type Provider = MailProvider;
    const NAME: &'static str = "send";
    const DESCRIPTION: &'static str = "Send mail to another agent of the same person";
    const EFFECT: EffectKind = EffectKind::ExternalWrite;
    const RISK: RiskLevel = RiskLevel::Medium;
    type Input = SendInput;
    type Needs = Needs;
    type Error = Failed;

    fn run(
        SendInput { agent, text }: SendInput,
        needs: Needs,
        out: &mut Stdout,
    ) -> Result<(), Failed> {
        send(needs, Correspondent::SamePerson(agent), &text, out)
    }
}

pub struct SendAcross;

impl Capability for SendAcross {
    type Provider = MailProvider;
    const NAME: &'static str = "send-across";
    const DESCRIPTION: &'static str = "Send mail to another person's agent";
    const EFFECT: EffectKind = EffectKind::ExternalWrite;
    const RISK: RiskLevel = RiskLevel::Medium;
    type Input = SendAcrossInput;
    type Needs = Needs;
    type Error = Failed;

    fn run(
        SendAcrossInput {
            agent,
            person,
            text,
        }: SendAcrossInput,
        needs: Needs,
        out: &mut Stdout,
    ) -> Result<(), Failed> {
        send(needs, Correspondent::Across(agent, person), &text, out)
    }
}

fn send(
    (http, settings): Needs,
    to: Correspondent,
    text: &Text,
    out: &mut Stdout,
) -> Result<(), Failed> {
    let endpoint = settings.into_inner();
    match endpoint.mailbox(&http)?.send(&to, text) {
        Ok(Sent::Stored) => print(out, &format!("stored for {to}\n")),
        Ok(Sent::Submitted) => print(out, &format!("sent to {to}\n")),
        Err(error) => Err(Failed::Send(to, error)),
    }
}

fn print(out: &mut Stdout, text: &str) -> Result<(), Failed> {
    io::Write::write_all(out, text.as_bytes()).map_err(|error| Failed::Output(error.kind()))
}

/// Why a command failed, printed with what to do next.
#[derive(Debug)]
pub enum Failed {
    Settings(Incomplete),
    Who(LookError),
    List(LookError),
    Read(MessageId, ReadError),
    Send(Correspondent, SendError),
    Output(io::ErrorKind),
}

impl From<Incomplete> for Failed {
    fn from(incomplete: Incomplete) -> Self {
        Self::Settings(incomplete)
    }
}

const WHO: &str = "`mail who` lists who you can write to";

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Settings(incomplete) => write!(f, "nothing was done: {incomplete}"),
            Self::Who(LookError::Unavailable(error)) => {
                write!(f, "could not check who you can write to: {error}")
            }
            Self::Who(LookError::Lost(lost)) => {
                write!(f, "{lost}; run `mail who` again, which is safe")
            }
            Self::List(LookError::Unavailable(error)) => {
                write!(f, "could not list your mail: {error}")
            }
            Self::List(LookError::Lost(lost)) => {
                write!(f, "{lost}; run `mail list` again, which is safe")
            }
            Self::Read(id, ReadError::NotFound) => write!(
                f,
                "there is no mail {id} in this mailbox; `mail list` shows what is unread"
            ),
            Self::Read(id, ReadError::Unavailable(error)) => {
                write!(f, "could not read mail {id}: {error}")
            }
            Self::Read(id, ReadError::Lost(lost)) => write!(
                f,
                "{lost}, and `mail list` may no longer show mail {id}; run `mail read {id}` again, which is safe"
            ),
            Self::Send(to, SendError::NoReader) => {
                write!(f, "nobody reads mail at {to}, so nothing was sent. {WHO}")
            }
            Self::Send(to, SendError::Denied) => write!(f, "nothing was sent to {to}; {WHO}"),
            Self::Send(to, SendError::Full) => write!(
                f,
                "the mailbox of {to} is full of unread mail, so nothing was sent; send this again after some is read"
            ),
            Self::Send(to, SendError::OverLimit) => write!(
                f,
                "over the mail server's sending limit, so nothing was sent to {to}; try again later"
            ),
            Self::Send(to, SendError::Unavailable(error)) => {
                write!(f, "nothing was sent to {to}: {error}")
            }
            Self::Send(to, SendError::Lost(lost)) => write!(
                f,
                "the mail to {to} may or may not have been sent: {lost}. Sending it again could deliver it twice"
            ),
            Self::Output(kind) => write!(f, "could not write the output: {kind}"),
        }
    }
}

impl Failure for Failed {
    fn code(&self) -> Code {
        Code::new(match self {
            Self::Settings(_) => "incomplete-settings",
            Self::Who(LookError::Unavailable(_))
            | Self::List(LookError::Unavailable(_))
            | Self::Read(_, ReadError::Unavailable(_))
            | Self::Send(_, SendError::Unavailable(_)) => "unavailable",
            Self::Who(LookError::Lost(_))
            | Self::List(LookError::Lost(_))
            | Self::Read(_, ReadError::Lost(_))
            | Self::Send(_, SendError::Lost(_)) => "answer-lost",
            Self::Read(_, ReadError::NotFound) => "no-such-mail",
            Self::Send(_, SendError::NoReader) => "no-reader",
            Self::Send(_, SendError::Denied) => "denied",
            Self::Send(_, SendError::Full) => "mailbox-full",
            Self::Send(_, SendError::OverLimit) => "over-limit",
            Self::Output(_) => "output-failed",
        })
    }
}

#[allow(unsafe_code)]
mod export {
    dekopon_provider_sdk::export!(super::MailProvider);
}
