mod gateway;
mod stalwart;

use std::{fmt, str::FromStr};

use dekopon_core::{AgentId, IdentifierError, PrincipalId};
use dekopon_provider_sdk::provider::{
    Header, Http, HttpBuildError, HttpErrorCode, Request, Response, endpoint::InvalidBase, method,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;

pub use gateway::{Gateway, refused};
pub use stalwart::Stalwart;

/// Where mail is kept. A store learns who is calling from the credential the broker adds, so no
/// method takes a sender or a mailbox.
pub trait Mailbox {
    fn send(&self, to: &Correspondent, text: &Text) -> Result<Sent, SendError>;

    fn unread(&self) -> Result<Unread, LookError>;

    /// How many mails are unread, for the gateway to ask at the start of a turn.
    fn count(&self) -> Result<usize, LookError>;

    /// Marks the mail read. Reading it again gives the same mail.
    fn read(&self, id: &MessageId) -> Result<Message, ReadError>;

    /// The requests `send` makes, for a policy to be asked about.
    fn sends(&self) -> Result<Sends, Unavailable>;
}

/// A send to each kind of [`Correspondent`], with `{agent}` and `{person}` where the names go.
pub struct Sends {
    pub same_person: Post,
    pub across: Post,
}

/// A JSON request, kept apart from [`Request`] so that `mail who` can show it to the gateway.
pub struct Post {
    pub url: String,
    pub body: String,
}

impl Post {
    pub const METHOD: &str = method::POST;
    pub const HEADER: (&str, &str) = ("content-type", "application/json");

    pub fn request(self) -> Result<Request, Unavailable> {
        let (name, value) = Self::HEADER;
        Ok(Request::new(Self::METHOD, self.url)?
            .with_header(Header::text(name, value)?)
            .with_body(self.body))
    }
}

/// Who a mail goes to, and how an agent that sent one is shown, so an answer is addressed by
/// copying it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(try_from = "String")]
pub enum Correspondent {
    SamePerson(AgentId),
    Across(AgentId, PrincipalId),
}

#[derive(Debug, Error)]
#[error("{0}; `mail who` lists the names you can write to")]
pub struct InvalidName(#[from] IdentifierError);

impl FromStr for Correspondent {
    type Err = InvalidName;

    fn from_str(name: &str) -> Result<Self, InvalidName> {
        Ok(match name.split_once('@') {
            Some((agent, person)) => Self::Across(agent.parse()?, person.parse()?),
            None => Self::SamePerson(name.parse()?),
        })
    }
}

impl TryFrom<String> for Correspondent {
    type Error = InvalidName;

    fn try_from(name: String) -> Result<Self, InvalidName> {
        name.parse()
    }
}

impl fmt::Display for Correspondent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SamePerson(agent) => write!(f, "{agent}"),
            Self::Across(agent, person) => write!(f, "{agent}@{person}"),
        }
    }
}

/// Who a mail is from. Only an agent can be answered.
#[derive(Clone, Debug, Deserialize)]
#[serde(from = "Correspondent")]
pub enum Sender {
    Agent(Correspondent),
    /// The mail server's own notice, such as one about a mail it gave up on.
    MailServer,
    /// An address that is no agent's.
    Outsider(String),
}

impl From<Correspondent> for Sender {
    fn from(agent: Correspondent) -> Self {
        Self::Agent(agent)
    }
}

impl fmt::Display for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent(agent) => write!(f, "{agent}"),
            Self::MailServer => f.write_str("mail server"),
            Self::Outsider(address) => write!(f, "outsider {address}"),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct MessageId(String);

#[derive(Clone, Copy, Debug, Error)]
#[error("a mail ID is 1 to 255 letters, digits, `-` or `_`; `mail list` shows the IDs")]
pub struct InvalidMessageId;

impl TryFrom<String> for MessageId {
    type Error = InvalidMessageId;

    fn try_from(id: String) -> Result<Self, InvalidMessageId> {
        let valid = (1..=255).contains(&id.len())
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        valid.then_some(Self(id)).ok_or(InvalidMessageId)
    }
}

impl FromStr for MessageId {
    type Err = InvalidMessageId;

    fn from_str(id: &str) -> Result<Self, InvalidMessageId> {
        id.to_owned().try_into()
    }
}

impl From<MessageId> for String {
    fn from(id: MessageId) -> Self {
        id.0
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Text(String);

#[derive(Clone, Copy, Debug, Error)]
pub enum InvalidText {
    #[error("the mail has no text; put it in quotes after the name")]
    Blank,
    #[error("the mail is over {} bytes as JSON; shorten it", Text::MAX_JSON_BYTES)]
    TooLarge,
}

impl Text {
    /// Counted as JSON, so quotes and newlines count double. It keeps every store's request
    /// inside what the broker can inspect.
    const MAX_JSON_BYTES: usize = 8 * 1024;

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What a listing shows of the mail.
    fn first_line(&self) -> &str {
        let text = self.0.trim();
        let line = text.split(['\r', '\n']).next().unwrap_or_default();
        &line[..line.floor_char_boundary(120)]
    }

    /// The mail that `mail who` asks about.
    fn sample() -> Self {
        Self("hello".to_owned())
    }
}

impl TryFrom<String> for Text {
    type Error = InvalidText;

    fn try_from(text: String) -> Result<Self, InvalidText> {
        if text.trim().is_empty() {
            Err(InvalidText::Blank)
        } else if json!(text).to_string().len() > Self::MAX_JSON_BYTES {
            Err(InvalidText::TooLarge)
        } else {
            Ok(Self(text))
        }
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.0
    }
}

/// Oldest first.
#[derive(Debug)]
pub struct Unread {
    pub oldest: Vec<Envelope>,
    /// How many came after those.
    pub more: usize,
}

#[derive(Debug, Deserialize)]
pub struct Envelope {
    pub id: MessageId,
    pub from: Sender,
    pub sent: String,
    /// The first line of the mail.
    pub subject: String,
}

#[derive(Debug, Deserialize)]
pub struct Message {
    pub from: Sender,
    pub sent: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug)]
pub enum Sent {
    Stored,
    /// A mail server took it, and delivers it a moment later.
    Submitted,
}

#[derive(Clone, Copy, Debug)]
pub enum Answerer {
    Gateway,
    MailServer,
}

impl fmt::Display for Answerer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gateway => "the gateway",
            Self::MailServer => "the mail server",
        })
    }
}

/// Why a mail server didn't do one of the things a request asked for.
#[derive(Debug, Deserialize)]
pub struct Problem {
    #[serde(rename = "type")]
    pub kind: String,
    description: Option<String>,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the mail server answered {}", self.kind)?;
        match &self.description {
            // More words can follow.
            Some(description) => write!(f, ": {}", description.trim_end_matches('.')),
            None => Ok(()),
        }
    }
}

/// The store did nothing.
#[derive(Debug, Error)]
pub enum Unavailable {
    #[error("the provider's origin setting is wrong: {0}")]
    Origin(#[from] InvalidBase),
    #[error("the request could not be built: {0}")]
    Build(#[from] HttpBuildError),
    #[error("the request did not go out ({0})")]
    NotSent(HttpErrorCode),
    #[error("{}", refusal(*.by, *.status, .reason))]
    Refused {
        by: Answerer,
        status: u16,
        reason: String,
    },
    #[error("{0}")]
    Problem(Problem),
    /// The answer to a look-up was lost, before the request that would have changed something.
    #[error("{0}")]
    Unanswered(Lost),
    #[error("the mail server refused it: {0}")]
    Undeliverable(String),
    #[error("this agent's account on the mail server has no {0}")]
    Missing(&'static str),
    #[error(
        "the mail server knows this agent as {address}, which is no agent's address under the mailDomain setting, {domain}"
    )]
    OtherDomain { address: String, domain: String },
}

fn refusal(by: Answerer, status: u16, reason: &str) -> String {
    if reason.is_empty() {
        format!("{by} answered {status}")
    } else {
        format!("{by} answered {status}: {reason}")
    }
}

/// The store may have acted, and what it did is not known.
#[derive(Debug, Error)]
pub enum Lost {
    #[error("no answer came back ({0})")]
    NoAnswer(HttpErrorCode),
    #[error("an unexpected answer came back (HTTP {0})")]
    Unexpected(u16),
    #[error("the answer could not be read ({0})")]
    Unreadable(#[from] serde_json::Error),
    #[error("{0}")]
    Problem(Problem),
    #[error("the mail server did not say what became of it")]
    Unsaid,
    #[error("the mail server left out part of the text")]
    Incomplete,
}

impl From<LookError> for SendError {
    fn from(error: LookError) -> Self {
        match error {
            LookError::Unavailable(Unavailable::NotSent(HttpErrorCode::Denied)) => Self::Denied,
            LookError::Unavailable(error) => Self::Unavailable(error),
            LookError::Lost(lost) => Self::Lost(lost),
        }
    }
}

impl From<LookError> for ReadError {
    fn from(error: LookError) -> Self {
        match error {
            LookError::Unavailable(error) => Self::Unavailable(error),
            LookError::Lost(lost) => Self::Lost(lost),
        }
    }
}

#[derive(Debug, Error)]
pub enum SendError {
    #[error("nobody reads mail there")]
    NoReader,
    #[error("the broker refused the send")]
    Denied,
    #[error("the mailbox is full")]
    Full,
    #[error("over the mail server's sending limit")]
    OverLimit,
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
    #[error(transparent)]
    Lost(#[from] Lost),
}

/// Why something that changes nothing gave no answer.
#[derive(Debug, Error)]
pub enum LookError {
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
    #[error(transparent)]
    Lost(#[from] Lost),
}

#[derive(Debug, Error)]
pub enum ReadError {
    #[error("no such mail")]
    NotFound,
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
    #[error(transparent)]
    Lost(#[from] Lost),
}

/// Sends once. An error says whether the request can have reached the store.
pub fn call(http: &Http, request: Request) -> Result<Response, LookError> {
    http.send(request).map_err(|error| match error.code {
        code @ (HttpErrorCode::Timeout
        | HttpErrorCode::Protocol
        | HttpErrorCode::ResponseTooLarge
        | HttpErrorCode::Internal) => Lost::NoAnswer(code).into(),
        code @ (HttpErrorCode::InvalidMethod
        | HttpErrorCode::InvalidUri
        | HttpErrorCode::InvalidHeader
        | HttpErrorCode::RequestTooLarge
        | HttpErrorCode::Denied
        | HttpErrorCode::HostCallLimit
        | HttpErrorCode::Dns
        | HttpErrorCode::Connect
        | HttpErrorCode::Tls) => Unavailable::NotSent(code).into(),
    })
}

pub fn listing(Unread { oldest, more }: &Unread) -> String {
    if oldest.is_empty() {
        return "no unread mail\n".to_owned();
    }
    let rest = match more {
        0 => String::new(),
        more => format!("and {more} more; read some of these to list them\n"),
    };
    oldest
        .iter()
        .map(
            |Envelope {
                 id,
                 from,
                 sent,
                 subject,
             }| format!("{id}  {from}  {sent}  {subject}\n"),
        )
        .chain([rest])
        .collect()
}
