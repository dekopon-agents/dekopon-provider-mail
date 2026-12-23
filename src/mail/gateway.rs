use std::fmt::Display;

use dekopon_provider_sdk::provider::{
    Http, HttpErrorCode, Request, Response, endpoint::Base, method,
};
use serde_json::json;

use super::{
    Correspondent, Envelope, LookError, Lost, Mailbox, Message, MessageId, Post, ReadError,
    SendError, Sends, Sent, Text, Unavailable, call,
};

/// Mail kept by the gateway, over its control API.
pub struct Gateway<'a> {
    http: &'a Http,
    origin: &'a Base,
}

const SEND: &str = "/v1/mail/send";
const SEND_ACROSS: &str = "/v1/mail/send-across";

impl<'a> Gateway<'a> {
    pub const fn new(http: &'a Http, origin: &'a Base) -> Self {
        Self { http, origin }
    }

    fn post(&self, route: &str, to: impl Display, text: &str) -> Result<Post, Unavailable> {
        Ok(Post {
            url: self.origin.join(&format!("{route}/{to}"))?,
            body: json!({ "text": text }).to_string(),
        })
    }
}

/// What a status other than 200 says became of the request.
pub fn refused(response: Response) -> LookError {
    match response.status {
        // The gateway answers these when it did nothing. Any other status comes from something in
        // between, and the gateway may have acted.
        status @ (400 | 401 | 403 | 404 | 409 | 503) => Unavailable::Refused {
            status,
            reason: String::from_utf8_lossy(&response.body).into_owned(),
        }
        .into(),
        status => Lost::Unexpected(status).into(),
    }
}

impl Mailbox for Gateway<'_> {
    fn send(&self, to: &Correspondent, text: &Text) -> Result<Sent, SendError> {
        let route = match to {
            Correspondent::SamePerson(_) => SEND,
            Correspondent::Across(..) => SEND_ACROSS,
        };
        let request = self.post(route, to, text.as_str())?.request()?;
        let response = call(self.http, request).map_err(|error| match error {
            LookError::Unavailable(Unavailable::NotSent(HttpErrorCode::Denied)) => {
                SendError::Denied
            }
            other => other.into(),
        })?;
        match response.status {
            200 => Ok(Sent::Stored),
            404 => Err(SendError::NoReader),
            409 => Err(SendError::Full),
            _ => Err(refused(response).into()),
        }
    }

    fn unread(&self) -> Result<Vec<Envelope>, LookError> {
        let url = self.origin.join("/v1/mail").map_err(Unavailable::from)?;
        let request = Request::new(method::GET, url).map_err(Unavailable::from)?;
        let response = call(self.http, request)?;
        match response.status {
            200 => Ok(serde_json::from_slice(&response.body).map_err(Lost::from)?),
            _ => Err(refused(response)),
        }
    }

    fn read(&self, id: &MessageId) -> Result<Message, ReadError> {
        let url = self
            .origin
            .join(&format!("/v1/mail/read/{id}"))
            .map_err(Unavailable::from)?;
        let request = Request::new(method::POST, url).map_err(Unavailable::from)?;
        let response = call(self.http, request)?;
        match response.status {
            200 => Ok(serde_json::from_slice(&response.body).map_err(Lost::from)?),
            404 => Err(ReadError::NotFound),
            _ => Err(refused(response).into()),
        }
    }

    fn sends(&self) -> Result<Sends, Unavailable> {
        const TEXT: &str = "hello";
        Ok(Sends {
            same_person: self.post(SEND, "{agent}", TEXT)?,
            across: self.post(SEND_ACROSS, "{agent}@{person}", TEXT)?,
        })
    }
}
