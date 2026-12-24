//! Runs `mail` natively and on the built component, with whatever a test puts behind it.

use std::{cell::RefCell, io, path::PathBuf, rc::Rc};

use dekopon_mail_provider::MailProvider;
use dekopon_provider_sdk::{
    CommandRunOutcome,
    provider::{
        self, HttpError, HttpErrorCode, NativeStdio, Port, Request, Response, StreamedRequest,
        StreamedResponse,
    },
};
use dekopon_provider_sdk_testkit::Harness;
use serde_json::Value;

use crate::contract::Printed;

pub type Exchange = (Request, Result<Response, HttpError>);

/// Answers a request that this agent of this person makes under this capability.
type Answer = dyn Fn((&str, &str), &str, Request) -> Result<Response, HttpError>;

#[derive(Clone)]
pub struct Host {
    settings: Value,
    answer: Rc<Answer>,
}

pub fn component() -> PathBuf {
    std::env::var_os("DEKOPON_PROVIDER_COMPONENT")
        .expect("DEKOPON_PROVIDER_COMPONENT must point at a freshly built component")
        .into()
}

pub fn failed(code: HttpErrorCode) -> HttpError {
    HttpError {
        code,
        message: "scripted".to_owned(),
    }
}

struct Call {
    host: Host,
    caller: (String, String),
    capability: String,
    exchanges: Rc<RefCell<Vec<Exchange>>>,
}

impl Port for Call {
    fn now_unix_millis(&mut self) -> u64 {
        panic!("mail reads no clock")
    }
    fn now_nanos(&mut self) -> u64 {
        panic!("mail reads no clock")
    }
    fn fill_random(&mut self, _: &mut [u8]) {
        panic!("mail uses no entropy")
    }
    fn settings(&mut self) -> Option<String> {
        Some(self.host.settings.to_string())
    }
    fn send(&mut self, request: Request) -> Result<Response, HttpError> {
        let caller = (&*self.caller.0, &*self.caller.1);
        let answer = (self.host.answer)(caller, &self.capability, request.clone());
        self.exchanges.borrow_mut().push((request, answer.clone()));
        answer
    }
    fn stream(&mut self, _: StreamedRequest<'_>) -> Result<StreamedResponse, HttpError> {
        panic!("mail streams nothing")
    }
}

#[derive(Clone, Default)]
struct Captured(Rc<RefCell<Vec<u8>>>);

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Host {
    pub fn new(
        settings: Value,
        answer: impl Fn((&str, &str), &str, Request) -> Result<Response, HttpError> + 'static,
    ) -> Self {
        Self {
            settings,
            answer: Rc::new(answer),
        }
    }

    pub fn invoke(
        &self,
        (agent, person): (&str, &str),
        capability: &str,
        input: &Value,
    ) -> (Printed, Vec<Exchange>) {
        let exchanges = Rc::new(RefCell::new(Vec::new()));
        let call = Call {
            host: self.clone(),
            caller: (agent.to_owned(), person.to_owned()),
            capability: capability.to_owned(),
            exchanges: Rc::clone(&exchanges),
        };
        let stdout = Captured::default();
        let stdio = NativeStdio {
            stdin: None,
            stdout: Box::new(stdout.clone()),
        };
        let exit = provider::with_port(call, || {
            provider::invoke_native::<MailProvider>(capability, &input.to_string(), stdio)
        });
        let printed = Printed {
            status: exit.status,
            stdout: String::from_utf8(stdout.0.take()).unwrap(),
            stderr: exit.stderr,
        };
        (printed, exchanges.take())
    }

    /// Replays the exchange to the built component, which must send the same requests and print
    /// the same. A command talks to one server only.
    pub fn invoke_component(
        &self,
        capability: &str,
        input: Value,
        exchanges: Vec<Exchange>,
    ) -> Printed {
        let mut server = "nowhere.example".to_owned();
        let exchanges: Vec<_> = exchanges
            .into_iter()
            .map(|(mut request, answer)| {
                let rest = request.uri.strip_prefix("https://").unwrap();
                let (host, path) = rest.split_at(rest.find('/').unwrap());
                server = host.to_owned();
                request.uri = path.to_owned();
                (request, answer.expect("an answer to replay"))
            })
            .collect();
        let output = Harness::<MailProvider>::get(component())
            .http_sequence(server, exchanges)
            .settings(self.settings.clone())
            .call(capability, input)
            .unwrap();
        Printed {
            status: output.status,
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: output.stderr,
        }
    }

    /// `mail` on the built component.
    pub fn built(&self, who: (&str, &str), words: &[&str]) -> Printed {
        let (capability, input) = match parse(words, false) {
            Ok(proposed) => proposed,
            Err(printed) => return printed,
        };
        let (native, exchanges) = self.invoke(who, &capability, &input);
        let printed = self.invoke_component(&capability, input, exchanges);
        assert_eq!(printed, native, "{words:?}");
        printed
    }

    /// `mail` without the component, for the failures of a host that the harness can't replay.
    pub fn native(&self, who: (&str, &str), words: &[&str]) -> Printed {
        match parse(words, false) {
            Ok((capability, input)) => self.invoke(who, &capability, &input).0,
            Err(printed) => printed,
        }
    }
}

pub fn parse(words: &[&str], stdin_piped: bool) -> Result<(String, Value), Printed> {
    let words: Vec<String> = words.iter().map(|&word| word.to_owned()).collect();
    match provider::command::<MailProvider>(&words, stdin_piped) {
        CommandRunOutcome::Proposed {
            capability, input, ..
        } => Ok((capability.to_string(), input)),
        CommandRunOutcome::Rendered {
            stdout,
            stderr,
            status,
        } => Err(Printed {
            status,
            stdout,
            stderr,
        }),
        CommandRunOutcome::Failed { error } => Err(Printed {
            status: 2,
            stdout: String::new(),
            stderr: error.message,
        }),
    }
}
