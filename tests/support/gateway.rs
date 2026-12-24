//! A stand-in for the gateway's mail routes, as its OpenAPI document gives them, and for the
//! broker's decision in front of them.

use std::collections::BTreeMap;

use dekopon_provider_sdk::provider::{HttpError, HttpErrorCode, Request, Response};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::host::failed;

pub const ORIGIN: &str = "https://gateway.example";

type Address = (String, String);

struct Mail {
    to: Address,
    from: Address,
    text: String,
    sent: String,
    read: bool,
}

/// What a policy sees of a request: the capability, then the request.
type Policy = fn(&str, &Request) -> bool;

pub struct Gateway {
    /// The mailboxes somebody reads, with what each agent is for.
    pub readers: Vec<(Address, Option<&'static str>)>,
    pub allows: Policy,
    /// Loses the answer, after the work is done.
    pub loses: Option<HttpErrorCode>,
    /// Fails before the work is done.
    pub fails: Option<HttpErrorCode>,
    /// Answers in the gateway's place, after the work is done.
    pub instead: Option<(u16, &'static str)>,
    /// Every request that arrived, and every one `who` asked about, in order.
    pub sent: Vec<Request>,
    pub asked: Vec<(String, Request)>,
    mail: Vec<Mail>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Sends {
    same_person: Template,
    across: Template,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Template {
    capability: String,
    method: String,
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    body: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewMail {
    text: String,
}

fn address((agent, person): (&str, &str)) -> Address {
    (agent.to_owned(), person.to_owned())
}

fn seen_by(person: &str, (agent, theirs): &Address) -> String {
    if theirs == person {
        agent.clone()
    } else {
        format!("{agent}@{theirs}")
    }
}

fn text(status: u16, body: impl Into<String>) -> Response {
    Response {
        status,
        headers: Vec::new(),
        body: body.into().into_bytes(),
    }
}

fn json(value: &Value) -> Response {
    text(200, value.to_string())
}

/// The broker signs a request other than a GET only if its body is a JSON object and says so.
fn signable(request: &Request) -> bool {
    let types: Vec<_> = request
        .headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("content-type"))
        .map(|header| header.value.as_slice())
        .collect();
    request.method == "GET"
        || (types == [b"application/json"]
            && serde_json::from_slice::<Map<String, Value>>(&request.body).is_ok())
}

impl Gateway {
    pub fn read_by(readers: &[((&str, &str), Option<&'static str>)]) -> Self {
        Self {
            readers: readers
                .iter()
                .map(|(reader, about)| (address(*reader), *about))
                .collect(),
            allows: |_, _| true,
            loses: None,
            fails: None,
            instead: None,
            sent: Vec::new(),
            asked: Vec::new(),
            mail: Vec::new(),
        }
    }

    pub fn answer(
        &mut self,
        caller: (&str, &str),
        capability: &str,
        request: Request,
    ) -> Result<Response, HttpError> {
        if !signable(&request) || !(self.allows)(capability, &request) {
            return Err(failed(HttpErrorCode::Denied));
        }
        if let Some(code) = self.fails {
            return Err(failed(code));
        }
        self.sent.push(request.clone());
        let response = self.route(&address(caller), capability, &request);
        match (self.loses, self.instead) {
            (Some(code), _) => Err(failed(code)),
            (None, Some((status, body))) => Ok(text(status, body)),
            (None, None) => Ok(response),
        }
    }

    // Each route is signed for one capability, and the path is compared as it was sent.
    fn route(&mut self, caller: &Address, capability: &str, request: &Request) -> Response {
        let path = request.uri.strip_prefix(ORIGIN).expect("the origin");
        match (request.method.as_str(), capability) {
            ("GET", "mail.list") if path == "/v1/mail" => self.list(caller),
            ("POST", "mail.who") if path == "/v1/mail/who" => self.who(caller, &request.body),
            ("POST", "mail.read") if path.starts_with("/v1/mail/read/") => {
                self.read(caller, &path["/v1/mail/read/".len()..])
            }
            ("POST", "mail.send") if path.starts_with("/v1/mail/send/") => {
                let agent = &path["/v1/mail/send/".len()..];
                let to = (agent.to_owned(), caller.1.clone());
                self.send(caller, to, &request.body)
            }
            ("POST", "mail.send-across") if path.starts_with("/v1/mail/send-across/") => {
                match path["/v1/mail/send-across/".len()..].split_once('@') {
                    Some(to) => self.send(caller, address(to), &request.body),
                    None => text(404, "name an agent and its person, as agent@person"),
                }
            }
            _ => text(401, ""),
        }
    }

    fn list(&self, caller: &Address) -> Response {
        let unread: Vec<Value> = (1..)
            .zip(&self.mail)
            .filter(|(_, mail)| mail.to == *caller && !mail.read)
            .map(|(id, mail)| {
                let line = mail.text.trim().lines().next().unwrap_or_default();
                json!({
                    "id": id.to_string(),
                    "from": seen_by(&caller.1, &mail.from),
                    "sent": mail.sent,
                    "subject": &line[..line.floor_char_boundary(120)],
                })
            })
            .collect();
        json(&json!(unread))
    }

    fn read(&mut self, caller: &Address, id: &str) -> Response {
        let mail = id
            .parse::<usize>()
            .ok()
            .and_then(|id| self.mail.get_mut(id.checked_sub(1)?))
            .filter(|mail| mail.to == *caller);
        let Some(mail) = mail else {
            return text(404, "there is no mail by that number in this mailbox");
        };
        mail.read = true;
        json(&json!({
            "from": seen_by(&caller.1, &mail.from),
            "sent": mail.sent,
            "text": mail.text,
        }))
    }

    fn send(&mut self, from: &Address, to: Address, body: &[u8]) -> Response {
        let Ok(NewMail { text: body }) = serde_json::from_slice(body) else {
            return text(400, r#"send {"text": string}"#);
        };
        if body.trim().is_empty() || json!(body).to_string().len() > 8 * 1024 {
            return text(400, "the mail has no text or is over 8192 bytes as JSON");
        }
        if !self.readers.iter().any(|(reader, _)| *reader == to) {
            return text(404, "nobody reads mail there, so nothing was stored");
        }
        let unread = |mail: &&Mail| mail.to == to && !mail.read;
        if self.mail.iter().filter(unread).count() >= 100 {
            return text(409, "that mailbox is full of unread mail");
        }
        let name = seen_by(&from.1, &to);
        self.mail.push(Mail {
            to,
            from: from.clone(),
            text: body,
            sent: format!("2026-01-02T03:04:{:02}Z", self.mail.len() % 60),
            read: false,
        });
        text(200, format!("stored for {name}"))
    }

    fn who(&mut self, caller: &Address, body: &[u8]) -> Response {
        let Ok(Sends {
            same_person,
            across,
        }) = serde_json::from_slice(body)
        else {
            return text(400, r#"send {"samePerson": request, "across": request}"#);
        };
        let (own, others): (Vec<_>, Vec<_>) = self
            .readers
            .iter()
            .filter(|(reader, _)| reader != caller)
            .partition(|(reader, _)| reader.1 == caller.1);
        let mut reachable = Vec::new();
        for (template, readers) in [(same_person, own), (across, others)] {
            for (reader, about) in readers {
                let filled = template.filled(caller, reader);
                if (self.allows)(&template.capability, &filled) {
                    let mut one = json!({ "to": seen_by(&caller.1, reader) });
                    if let Some(about) = about {
                        one["about"] = json!(about);
                    }
                    reachable.push(one);
                }
                self.asked.push((template.capability.clone(), filled));
            }
        }
        json(&json!(reachable))
    }
}

impl Template {
    fn filled(&self, from: &Address, to: &Address) -> Request {
        let fill = |template: &str| {
            template
                .replace("{agent}", &to.0)
                .replace("{person}", &to.1)
                .replace("{from}", &format!("{}@{}", from.0, from.1))
        };
        self.headers.iter().fold(
            Request::new(self.method.clone(), fill(&self.url))
                .expect("a request")
                .with_body(fill(&self.body)),
            |request, (name, value)| {
                request.with_header(
                    dekopon_provider_sdk::provider::Header::text(name, value).expect("a header"),
                )
            },
        )
    }
}
