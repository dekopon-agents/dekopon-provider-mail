use std::collections::HashMap;

use dekopon_core::{AgentId, PrincipalId};
use dekopon_provider_sdk::provider::{Http, Request, Response, endpoint::Base, method};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{
    Answerer, Correspondent, Envelope, LookError, Lost, Mailbox, Message, MessageId, Post, Problem,
    ReadError, SendError, Sender, Sends, Sent, Text, Unavailable, Unread, call,
};

const USING: [&str; 3] = [
    "urn:ietf:params:jmap:core",
    "urn:ietf:params:jmap:mail",
    "urn:ietf:params:jmap:submission",
];

/// Mail kept by a Stalwart server, over JMAP. Each person has a domain under the mail domain, and
/// each of their agents an address in it: `reviewer@alice.agents.example`.
pub struct Stalwart<'a> {
    http: &'a Http,
    origin: &'a Base,
    domain: &'a str,
}

struct Account {
    id: String,
    address: String,
    person: PrincipalId,
}

/// What a send names besides its two addresses and its text.
struct Desk<'a> {
    account: &'a str,
    drafts: &'a str,
    identity: &'a str,
}

impl<'a> Stalwart<'a> {
    pub const fn new(http: &'a Http, origin: &'a Base, domain: &'a str) -> Self {
        Self {
            http,
            origin,
            domain,
        }
    }

    fn agent_at(&self, address: &str) -> Option<(AgentId, PrincipalId)> {
        let (agent, domain) = address.split_once('@')?;
        let person = domain.strip_suffix(self.domain)?.strip_suffix('.')?;
        Some((agent.parse().ok()?, person.parse().ok()?))
    }

    fn sender(&self, from: Option<Vec<Address>>, reader: &Account) -> Sender {
        let address = from
            .and_then(|from| from.into_iter().next())
            .map(|Address { email }| email)
            .unwrap_or_default();
        let is_notice = address
            .split('@')
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("MAILER-DAEMON"));
        match self.agent_at(&address) {
            _ if is_notice => Sender::MailServer,
            Some((agent, person)) if person == reader.person => {
                Sender::Agent(Correspondent::SamePerson(agent))
            }
            Some((agent, person)) => Sender::Agent(Correspondent::Across(agent, person)),
            None => Sender::Outsider(address),
        }
    }

    fn account(&self) -> Result<Account, LookError> {
        let url = self
            .origin
            .join("/jmap/session")
            .map_err(Unavailable::from)?;
        let request = Request::new(method::GET, url).map_err(Unavailable::from)?;
        let Session {
            username: address,
            primary_accounts: PrimaryAccounts { mail: id },
        } = answered(&call(self.http, request)?)?;
        match self.agent_at(&address) {
            Some((_, person)) => Ok(Account {
                id,
                address,
                person,
            }),
            None => Err(Unavailable::OtherDomain {
                address,
                domain: self.domain.to_owned(),
            }
            .into()),
        }
    }

    fn post<const N: usize>(&self, calls: [(&str, Value); N]) -> Result<Post, Unavailable> {
        let calls: Vec<Value> = (0..)
            .zip(calls)
            .map(|(index, (method, arguments))| json!([method, arguments, index.to_string()]))
            .collect();
        Ok(Post {
            url: self.origin.join("/jmap")?,
            body: json!({ "using": USING, "methodCalls": calls }).to_string(),
        })
    }

    fn ask<const N: usize>(&self, calls: [(&str, Value); N]) -> Result<Answers, LookError> {
        answered(&call(self.http, self.post(calls)?.request()?)?)
    }

    /// One request makes the mail, sends it and asks what became of it: the server answers
    /// "created" for mail it then refuses.
    fn mail(&self, desk: &Desk, from: &str, to: &str, text: &Text) -> Result<Post, Unavailable> {
        let Desk {
            account,
            drafts,
            identity,
        } = desk;
        self.post([
            (
                "Email/set",
                json!({ "accountId": account, "create": { "draft": {
                    "mailboxIds": { *drafts: true },
                    "keywords": { "$seen": true },
                    "from": [{ "email": from }],
                    "to": [{ "email": to }],
                    "subject": text.first_line(),
                    "textBody": [{ "partId": "text", "type": "text/plain" }],
                    "bodyValues": { "text": { "value": text.as_str() } },
                } } }),
            ),
            (
                "EmailSubmission/set",
                json!({ "accountId": account, "create": { "send": {
                    "emailId": "#draft",
                    "identityId": identity,
                    "envelope": {
                        "mailFrom": { "email": from },
                        "rcptTo": [{ "email": to }],
                    },
                } } }),
            ),
            (
                "EmailSubmission/get",
                json!({ "accountId": account, "ids": ["#send"], "properties": ["deliveryStatus"] }),
            ),
        ])
    }

    /// Everything a send has to look up. Nothing is sent before it is known.
    fn look_up(&self) -> Result<(Account, String, String), LookError> {
        let account = self.account()?;
        let mut answers = self.ask([
            (
                "Mailbox/get",
                json!({ "accountId": account.id, "ids": null, "properties": ["id", "role"] }),
            ),
            (
                "Identity/get",
                json!({ "accountId": account.id, "ids": null, "properties": ["id", "email"] }),
            ),
        ])?;
        let drafts = answers
            .take::<Found<Folder>>("0")?
            .list
            .into_iter()
            .find(Folder::holds_drafts)
            .ok_or(Unavailable::Missing("drafts folder"))?;
        let identity = answers
            .take::<Found<Identity>>("1")?
            .list
            .into_iter()
            .find(|identity| identity.email == account.address)
            .ok_or(Unavailable::Missing("identity for its own address"))?;
        Ok((account, drafts.id, identity.id))
    }
}

fn unread_filter() -> Value {
    json!({ "notKeyword": "$seen" })
}

fn answered<T: DeserializeOwned>(response: &Response) -> Result<T, LookError> {
    #[derive(Deserialize)]
    struct Detail {
        detail: String,
    }
    match response.status {
        200 => Ok(serde_json::from_slice(&response.body).map_err(Lost::from)?),
        // The server answers these before it reads what was asked of it.
        status @ (400 | 401 | 403 | 404 | 413 | 429) => Err(Unavailable::Refused {
            by: Answerer::MailServer,
            status,
            reason: serde_json::from_slice(&response.body).map_or_else(
                |_| String::from_utf8_lossy(&response.body).into_owned(),
                |Detail { detail }| detail,
            ),
        }
        .into()),
        status => Err(Lost::Unexpected(status).into()),
    }
}

/// A look-up before the one request that sends, or marks as read, has changed nothing.
fn nothing_yet(error: LookError) -> LookError {
    match error {
        LookError::Unavailable(error) => error.into(),
        LookError::Lost(lost) => Unavailable::Unanswered(lost).into(),
    }
}

impl Mailbox for Stalwart<'_> {
    fn send(&self, to: &Correspondent, text: &Text) -> Result<Sent, SendError> {
        let (account, drafts, identity) = self.look_up().map_err(nothing_yet)?;
        let (agent, person) = match to {
            Correspondent::SamePerson(agent) => (agent, &account.person),
            Correspondent::Across(agent, person) => (agent, person),
        };
        let desk = Desk {
            account: &account.id,
            drafts: &drafts,
            identity: &identity,
        };
        let to = format!("{agent}@{person}.{}", self.domain);
        let request = self.mail(&desk, &account.address, &to, text)?.request()?;
        let mut answers: Answers = answered(&call(self.http, request)?)?;

        if let Some(problem) = answers.take::<Changed>("0")?.refusal("draft") {
            return Err(Unavailable::Problem(problem).into());
        }
        match answers.take::<Changed>("1")?.refusal("send") {
            None => {}
            Some(problem) if problem.kind == "overQuota" => return Err(SendError::OverLimit),
            Some(problem) => return Err(Unavailable::Problem(problem).into()),
        }
        let Delivery {
            delivered,
            smtp_reply,
        } = answers
            .answer::<Found<Submission>>("2")?
            // The mail may have gone by now, whatever kept the server from saying.
            .map_err(Lost::Problem)?
            .list
            .into_iter()
            .flat_map(|submission| submission.delivery_status.into_values())
            .next()
            .ok_or(Lost::Unsaid)?;
        if delivered != "no" {
            return Ok(Sent::Submitted);
        }
        let is = |code| smtp_reply.starts_with(code);
        // The second is what a person nobody has set up gets: their domain isn't the server's.
        if is("550 5.1.1") || is("550 5.7.1") {
            Err(SendError::NoReader)
        } else if is("452 4.4.5") {
            Err(SendError::OverLimit)
        } else {
            Err(Unavailable::Undeliverable(smtp_reply).into())
        }
    }

    fn unread(&self) -> Result<Unread, LookError> {
        let account = self.account()?;
        let mut answers = self.ask([
            (
                "Email/query",
                json!({
                    "accountId": account.id,
                    "filter": unread_filter(),
                    "sort": [{ "property": "receivedAt", "isAscending": true }],
                    "limit": 100,
                    "calculateTotal": true,
                }),
            ),
            (
                "Email/get",
                json!({
                    "accountId": account.id,
                    "#ids": { "resultOf": "0", "name": "Email/query", "path": "/ids" },
                    "properties": ["id", "from", "receivedAt", "subject"],
                }),
            ),
        ])?;
        let Matches { ids, total } = answers.take("0")?;
        let Found { list: mut heads } = answers.take::<Found<Head>>("1")?;
        Ok(Unread {
            more: total.saturating_sub(ids.len()),
            // The standard promises an order for the first answer only.
            oldest: ids
                .iter()
                .filter_map(|id| {
                    let at = heads.iter().position(|head| head.id == *id)?;
                    Some(heads.swap_remove(at))
                })
                .map(|head| Envelope {
                    id: head.id,
                    from: self.sender(head.from, &account),
                    sent: head.received_at,
                    subject: head.subject.unwrap_or_default(),
                })
                .collect(),
        })
    }

    fn count(&self) -> Result<usize, LookError> {
        let account = self.account()?;
        let Matches { total, .. } = self
            .ask([(
                "Email/query",
                json!({
                    "accountId": account.id,
                    "filter": unread_filter(),
                    "limit": 0,
                    "calculateTotal": true,
                }),
            )])?
            .take("0")?;
        Ok(total)
    }

    fn read(&self, id: &MessageId) -> Result<Message, ReadError> {
        let account = self.account().map_err(nothing_yet)?;
        let mut answers = self.ask([
            (
                "Mailbox/get",
                json!({ "accountId": account.id, "ids": null, "properties": ["id", "role"] }),
            ),
            (
                "Email/get",
                json!({
                    "accountId": account.id,
                    "ids": [id],
                    "properties": ["from", "receivedAt", "mailboxIds", "textBody", "bodyValues"],
                    "fetchTextBodyValues": true,
                }),
            ),
            (
                "Email/set",
                json!({ "accountId": account.id, "update": {
                    id.to_string(): { "keywords/$seen": true },
                } }),
            ),
        ])?;
        // The same request marks the mail read, so a refusal of these two may still have hidden it
        // from the listing.
        let Found { list: folders } = answers
            .answer::<Found<Folder>>("0")?
            .map_err(Lost::Problem)?;
        let mail = answers
            .answer::<Found<Mail>>("1")?
            .map_err(Lost::Problem)?
            .list
            .into_iter()
            .next()
            // IDs repeat between accounts, so the ID of a mail to another agent can be that of a
            // draft this one sent.
            .filter(|mail| {
                !folders.iter().any(|folder| {
                    folder.holds_drafts() && mail.mailbox_ids.contains_key(&folder.id)
                })
            })
            .ok_or(ReadError::NotFound)?;
        if let Some(problem) = answers.take::<Changed>("2")?.refusal(&id.to_string()) {
            return Err(Unavailable::Problem(problem).into());
        }
        let Mail {
            from,
            received_at,
            text_body,
            mut body_values,
            ..
        } = mail;
        Ok(Message {
            from: self.sender(from, &account),
            sent: received_at,
            // An image shown between the lines is listed here too, and has no text to give.
            text: text_body
                .into_iter()
                .filter(|part| part.media_type.starts_with("text/"))
                .map(|part| Some(body_values.remove(&part.part_id?)?.value))
                .collect::<Option<_>>()
                .ok_or(Lost::Incomplete)?,
        })
    }

    fn sends(&self) -> Result<Sends, Unavailable> {
        // `mail who` is signed in to the gateway and not to the mail server, so it can't look
        // these up, and no policy reads them.
        let desk = Desk {
            account: "account",
            drafts: "drafts",
            identity: "identity",
        };
        let from = format!("{{from}}.{}", self.domain);
        let to = format!("{{agent}}@{{person}}.{}", self.domain);
        let post = || self.mail(&desk, &from, &to, &Text::sample());
        Ok(Sends {
            same_person: post()?,
            across: post()?,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    username: String,
    primary_accounts: PrimaryAccounts,
}

#[derive(Deserialize)]
struct PrimaryAccounts {
    #[serde(rename = "urn:ietf:params:jmap:mail")]
    mail: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answers {
    method_responses: Vec<(String, Value, String)>,
}

impl Answers {
    /// What the server said to one call, or why it refused that call.
    fn answer<T: DeserializeOwned>(&mut self, id: &str) -> Result<Result<T, Problem>, Lost> {
        let at = self
            .method_responses
            .iter()
            .position(|(_, _, answers)| answers == id)
            .ok_or(Lost::Unsaid)?;
        let (name, answer, _) = self.method_responses.swap_remove(at);
        Ok(if name == "error" {
            Err(serde_json::from_value(answer)?)
        } else {
            Ok(serde_json::from_value(answer)?)
        })
    }

    fn take<T: DeserializeOwned>(&mut self, id: &str) -> Result<T, LookError> {
        self.answer(id)?.map_err(|problem| {
            // `serverFail` and its kin come from a failure on the way. The rest are refusals.
            if problem.kind.starts_with("server") {
                Lost::Problem(problem).into()
            } else {
                Unavailable::Problem(problem).into()
            }
        })
    }
}

#[derive(Deserialize)]
struct Found<T> {
    list: Vec<T>,
}

#[derive(Deserialize)]
struct Matches {
    ids: Vec<MessageId>,
    total: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    not_created: Option<HashMap<String, Problem>>,
    not_updated: Option<HashMap<String, Problem>>,
}

impl Changed {
    fn refusal(self, id: &str) -> Option<Problem> {
        [self.not_created, self.not_updated]
            .into_iter()
            .flatten()
            .find_map(|mut refused| refused.remove(id))
    }
}

#[derive(Deserialize)]
struct Folder {
    id: String,
    role: Option<String>,
}

impl Folder {
    fn holds_drafts(&self) -> bool {
        self.role.as_deref() == Some("drafts")
    }
}

#[derive(Deserialize)]
struct Identity {
    id: String,
    email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Submission {
    delivery_status: HashMap<String, Delivery>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    delivered: String,
    smtp_reply: String,
}

#[derive(Deserialize)]
struct Address {
    email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Head {
    id: MessageId,
    from: Option<Vec<Address>>,
    received_at: String,
    subject: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mail {
    from: Option<Vec<Address>>,
    received_at: String,
    mailbox_ids: HashMap<String, bool>,
    text_body: Vec<Part>,
    body_values: HashMap<String, BodyValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Part {
    part_id: Option<String>,
    #[serde(rename = "type")]
    media_type: String,
}

#[derive(Deserialize)]
struct BodyValue {
    value: String,
}
