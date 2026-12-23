use dekopon_provider_sdk::provider::{Capability, Http, Provider, endpoint::Base};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    MailProvider, SendAcross, SendMail,
    mail::{Correspondent, LookError, Lost, Mailbox, Post, Sends, Unavailable, call, refused},
};

#[derive(Debug, Deserialize)]
pub struct Reachable {
    to: Correspondent,
    /// What the agent is for. Absent once it has left the gateway's configuration.
    about: Option<String>,
}

/// Asks the gateway which mailboxes the store's own sends would reach. The gateway knows who reads
/// mail and has the broker decide each request, so the answer is the one a real send would get.
pub fn ask(
    http: &Http,
    gateway: &Base,
    mailbox: &impl Mailbox,
) -> Result<Vec<Reachable>, LookError> {
    let Sends {
        same_person,
        across,
    } = mailbox.sends()?;
    let question = Post {
        url: gateway.join("/v1/mail/who").map_err(Unavailable::from)?,
        body: json!({
            "samePerson": template::<SendMail>(same_person),
            "across": template::<SendAcross>(across),
        })
        .to_string(),
    };
    let response = call(http, question.request()?)?;
    match response.status {
        200 => Ok(serde_json::from_slice(&response.body).map_err(Lost::from)?),
        _ => Err(refused(response)),
    }
}

fn template<C: Capability<Provider = MailProvider>>(Post { url, body }: Post) -> Value {
    let (name, value) = Post::HEADER;
    json!({
        "capability": format!("{}.{}", MailProvider::ID, C::NAME),
        "method": Post::METHOD,
        "url": url,
        "headers": { name: value },
        "body": body,
    })
}

pub fn listing(reachable: &[Reachable]) -> String {
    if reachable.is_empty() {
        return "no policy here lets this agent write to anyone who reads mail; an agent is listed once it has run where it may read mail\n".to_owned();
    }
    let names: Vec<String> = reachable.iter().map(|one| one.to.to_string()).collect();
    let width = names.iter().map(String::len).max().unwrap_or_default();
    names
        .iter()
        .zip(reachable)
        .map(|(name, Reachable { about, .. })| {
            let about = match about {
                // One line for each name, though a description may have several.
                Some(about) => about.split_whitespace().collect::<Vec<_>>().join(" "),
                None => "no longer configured here, so it may never read this".to_owned(),
            };
            format!("{name:width$}  {about}\n")
        })
        .collect()
}
