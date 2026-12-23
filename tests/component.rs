#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

#[path = "support/contract.rs"]
mod contract;
#[path = "support/gateway.rs"]
mod gateway;

use std::{cell::RefCell, io, path::PathBuf, rc::Rc};

use contract::{BOBS, Mail, PLANNER, Printed, REVIEWER, conforms, done, list, refused};
use dekopon_mail_provider::MailProvider;
use dekopon_provider_sdk::{
    CommandRunOutcome, EffectKind,
    provider::{
        self, HttpError, HttpErrorCode, NativeStdio, Port, Request, Response, StreamedRequest,
        StreamedResponse,
    },
};
use dekopon_provider_sdk_testkit::{ConformanceError, Harness, conformance};
use gateway::{Gateway, ORIGIN};
use serde_json::{Value, json};

fn component() -> PathBuf {
    std::env::var_os("DEKOPON_PROVIDER_COMPONENT")
        .expect("DEKOPON_PROVIDER_COMPONENT must point at a freshly built component")
        .into()
}

type Shared = Rc<RefCell<Gateway>>;
type Exchange = (Request, Result<Response, HttpError>);

fn shared(gateway: Gateway) -> Shared {
    Rc::new(RefCell::new(gateway))
}

fn everyone() -> Shared {
    shared(Gateway::read_by(&[
        (PLANNER, Some("Plans releases")),
        (REVIEWER, Some("Reads release notes")),
        (BOBS, Some("Reads Bob's notes")),
    ]))
}

/// The host a provider sees when it runs natively, with the stand-in behind it.
struct Host {
    gateway: Shared,
    caller: (String, String),
    capability: String,
    exchanges: Rc<RefCell<Vec<Exchange>>>,
}

impl Port for Host {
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
        Some(json!({ "origin": ORIGIN }).to_string())
    }
    fn send(&mut self, request: Request) -> Result<Response, HttpError> {
        let caller = (&*self.caller.0, &*self.caller.1);
        let answer = self
            .gateway
            .borrow_mut()
            .answer(caller, &self.capability, request.clone());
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

fn invoke(
    gateway: &Shared,
    (agent, person): (&str, &str),
    capability: &str,
    input: &Value,
) -> (Printed, Vec<Exchange>) {
    let exchanges = Rc::new(RefCell::new(Vec::new()));
    let host = Host {
        gateway: Rc::clone(gateway),
        caller: (agent.to_owned(), person.to_owned()),
        capability: capability.to_owned(),
        exchanges: Rc::clone(&exchanges),
    };
    let stdout = Captured::default();
    let stdio = NativeStdio {
        stdin: None,
        stdout: Box::new(stdout.clone()),
    };
    let exit = provider::with_port(host, || {
        provider::invoke_native::<MailProvider>(capability, &input.to_string(), stdio)
    });
    let printed = Printed {
        status: exit.status,
        stdout: String::from_utf8(stdout.0.take()).unwrap(),
        stderr: exit.stderr,
    };
    (printed, exchanges.take())
}

/// Replays the exchange to the built component, which must send the same request and print the same.
fn invoke_component(capability: &str, input: Value, exchanges: Vec<Exchange>) -> Printed {
    let exchanges: Vec<_> = exchanges
        .into_iter()
        .map(|(mut request, answer)| {
            request.uri = request.uri.strip_prefix(ORIGIN).unwrap().to_owned();
            (request, answer.expect("an answer to replay"))
        })
        .collect();
    let output = Harness::<MailProvider>::get(component())
        .http_sequence(ORIGIN.strip_prefix("https://").unwrap(), exchanges)
        .settings(json!({ "origin": ORIGIN }))
        .call(capability, input)
        .unwrap();
    Printed {
        status: output.status,
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: output.stderr,
    }
}

fn parse(words: &[&str], stdin_piped: bool) -> Result<(String, Value), Printed> {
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

/// `mail` on the built component.
fn built(gateway: &Shared, who: (&str, &str), words: &[&str]) -> Printed {
    let (capability, input) = match parse(words, false) {
        Ok(proposed) => proposed,
        Err(printed) => return printed,
    };
    let (native, exchanges) = invoke(gateway, who, &capability, &input);
    let printed = invoke_component(&capability, input, exchanges);
    assert_eq!(printed, native, "{words:?}");
    printed
}

/// `mail` without the component, for the failures of a host that the harness can't replay.
fn native(gateway: &Shared, who: (&str, &str), words: &[&str]) -> Printed {
    match parse(words, false) {
        Ok((capability, input)) => invoke(gateway, who, &capability, &input).0,
        Err(printed) => printed,
    }
}

fn paths(gateway: &Shared) -> Vec<String> {
    let gateway = gateway.borrow();
    gateway
        .sent
        .iter()
        .map(|request| {
            let path = request.uri.strip_prefix(ORIGIN).unwrap();
            format!("{} {path}", request.method)
        })
        .collect()
}

#[test]
fn the_built_component_conforms() -> Result<(), ConformanceError> {
    conformance::<MailProvider>(component())
}

#[test]
fn the_built_component_keeps_the_store_contract() {
    let gateway = everyone();
    let mail: Mail = &|who, words| built(&gateway, who, words);
    conforms(mail);
}

#[test]
fn each_command_is_one_capability_and_a_person_in_the_name_makes_it_another() {
    let manifest = provider::manifest::<MailProvider>().unwrap();
    let declared: Vec<_> = manifest
        .capabilities
        .iter()
        .map(|capability| (capability.id.as_str(), capability.effect))
        .collect();
    assert_eq!(
        declared,
        [
            ("mail.who", EffectKind::ReadOnly),
            ("mail.list", EffectKind::ReadOnly),
            ("mail.read", EffectKind::LocalWrite),
            ("mail.send", EffectKind::ExternalWrite),
            ("mail.send-across", EffectKind::ExternalWrite),
        ]
    );
    for (words, capability, input) in [
        (vec!["who"], "mail.who", json!({})),
        (vec!["list"], "mail.list", json!({})),
        (vec!["read", "17"], "mail.read", json!({"id": "17"})),
        (
            vec!["send", "reviewer", "hi"],
            "mail.send",
            json!({"agent": "reviewer", "text": "hi"}),
        ),
        (
            vec!["send", "reviewer@bob", "hi"],
            "mail.send-across",
            json!({"agent": "reviewer", "person": "bob", "text": "hi"}),
        ),
    ] {
        assert_eq!(parse(&words, false), Ok((capability.to_owned(), input)));
    }
}

#[test]
fn a_name_reaches_the_path_unchanged() {
    let gateway = everyone();
    for (name, path) in [
        ("reviewer", "POST /v1/mail/send/reviewer"),
        ("reviewer@bob", "POST /v1/mail/send-across/reviewer@bob"),
        ("a.b-c_9", "POST /v1/mail/send/a.b-c_9"),
        ("a.b@c-d_9", "POST /v1/mail/send-across/a.b@c-d_9"),
    ] {
        built(&gateway, PLANNER, &["send", name, "../../who?x=/v1/mail#"]);
        assert_eq!(paths(&gateway).last().unwrap(), path);
    }
    built(&gateway, PLANNER, &["read", "17"]);
    assert_eq!(paths(&gateway).last().unwrap(), "POST /v1/mail/read/17");
}

#[test]
fn nothing_that_could_change_the_path_is_sent() {
    let gateway = everyone();
    let names = [
        "",
        "../who",
        "reviewer/../who",
        "reviewer?to=x",
        "reviewer#x",
        "reviewer%40bob",
        "reviewer@bob/x",
        "reviewer@bob@carol",
        "@bob",
        "reviewer@",
        "Reviewer",
        "re viewer",
        "reviewer\n",
        "{agent}",
        "réviewer",
    ];
    for name in names {
        let reason = refused(built(&gateway, PLANNER, &["send", name, "hi"]));
        assert!(reason.contains("`mail who`"), "{name:?}: {reason}");
    }
    for id in ["", "../send/reviewer", "1/2", "1?x", "%31", "1 ", "17#"] {
        let reason = refused(built(&gateway, PLANNER, &["read", id]));
        assert!(reason.contains("`mail list`"), "{id:?}: {reason}");
    }
    // The broker can be asked for a capability directly, without the command's own checks.
    let mut inputs = vec![
        ("mail.send", json!({"agent": "reviewer@bob", "text": "hi"})),
        (
            "mail.send",
            json!({"agent": "reviewer", "person": "bob", "text": "hi"}),
        ),
        ("mail.send", json!({"agent": "reviewer", "text": " \n"})),
        ("mail.read", json!({"id": "../who"})),
    ];
    for name in names {
        inputs.push(("mail.send", json!({"agent": name, "text": "hi"})));
        inputs.push((
            "mail.send-across",
            json!({"agent": "reviewer", "person": name, "text": "hi"}),
        ));
    }
    for (capability, input) in inputs {
        let (native, exchanges) = invoke(&gateway, PLANNER, capability, &input);
        assert!(exchanges.is_empty(), "{capability} {input}");
        let printed = invoke_component(capability, input.clone(), exchanges);
        assert_eq!(printed, native);
        assert_eq!(printed.status, 2, "{capability} {input}");
    }
    assert!(gateway.borrow().sent.is_empty());
}

#[test]
fn who_asks_about_the_very_requests_send_makes() {
    let gateway = everyone();
    done(built(&gateway, PLANNER, &["who"]));
    let asked = std::mem::take(&mut gateway.borrow_mut().asked);
    assert_eq!(asked.len(), 2);
    for (name, asked) in ["reviewer", "reviewer@bob"].into_iter().zip(asked) {
        let (capability, input) = parse(&["send", name, "hello"], false).unwrap();
        let (_, mut exchanges) = invoke(&gateway, PLANNER, &capability, &input);
        let (request, _) = exchanges.remove(0);
        assert_eq!(asked, (capability, request));
    }
}

#[test]
fn who_shows_only_what_the_policy_lets_through_and_a_refused_send_points_there() {
    let gateway = everyone();
    gateway.borrow_mut().allows =
        |_, request| !request.uri.contains("/send") || request.uri.ends_with("/reviewer@bob");
    assert_eq!(
        done(built(&gateway, PLANNER, &["who"])),
        "reviewer@bob  Reads Bob's notes\n"
    );
    done(built(&gateway, PLANNER, &["send", "reviewer@bob", "hi"]));
    assert_eq!(
        refused(native(&gateway, PLANNER, &["send", "reviewer", "hi"])),
        "nothing was sent to reviewer; `mail who` lists who you can write to\n"
    );
    assert_eq!(
        list(&|who, words| native(&gateway, who, words), REVIEWER),
        []
    );

    gateway.borrow_mut().allows = |_, request| !request.uri.contains("/send");
    assert_eq!(
        done(built(&gateway, PLANNER, &["who"])),
        "no policy here lets this agent write to anyone who reads mail; an agent is listed once it has run where it may read mail\n"
    );
}

#[test]
fn who_keeps_each_agent_on_one_line_and_says_which_have_left() {
    let gateway = shared(Gateway::read_by(&[
        (
            REVIEWER,
            Some("Reads release notes.\nAsk it about  dates.\n"),
        ),
        (("old", "alice"), None),
    ]));
    assert_eq!(
        done(built(&gateway, PLANNER, &["who"])),
        "reviewer  Reads release notes. Ask it about dates.\n\
         old       no longer configured here, so it may never read this\n"
    );
}

const NO_ANSWER: [HttpErrorCode; 4] = [
    HttpErrorCode::Timeout,
    HttpErrorCode::Protocol,
    HttpErrorCode::ResponseTooLarge,
    HttpErrorCode::Internal,
];

#[test]
fn a_send_with_a_lost_answer_is_sent_once_and_says_it_may_have_arrived() {
    for code in NO_ANSWER {
        let gateway = everyone();
        gateway.borrow_mut().loses = Some(code);
        assert_eq!(
            refused(native(&gateway, PLANNER, &["send", "reviewer", "hi"])),
            format!(
                "the mail to reviewer may or may not have been sent: no answer came back ({code}). Sending it again could deliver it twice\n"
            )
        );
        gateway.borrow_mut().loses = None;
        assert_eq!(paths(&gateway).len(), 1);
        assert_eq!(
            list(&|who, words| native(&gateway, who, words), REVIEWER).len(),
            1
        );
    }
}

#[test]
fn a_lost_answer_to_anything_else_says_to_run_it_again_which_works() {
    for code in NO_ANSWER {
        let gateway = everyone();
        done(native(&gateway, PLANNER, &["send", "reviewer", "urgent"]));
        for (words, last) in [
            (vec!["who"], "planner"),
            (vec!["list"], "urgent"),
            (vec!["read", "1"], "urgent"),
        ] {
            gateway.borrow_mut().loses = Some(code);
            let reason = refused(native(&gateway, REVIEWER, &words));
            let again = format!("run `mail {}` again, which is safe", words.join(" "));
            assert!(reason.contains(&again), "{reason}");
            assert!(reason.contains(code.as_str()), "{reason}");
            gateway.borrow_mut().loses = None;
            assert!(done(native(&gateway, REVIEWER, &words)).contains(last));
        }
    }
}

#[test]
fn a_request_that_never_left_says_nothing_was_sent() {
    for code in [
        HttpErrorCode::RequestTooLarge,
        HttpErrorCode::HostCallLimit,
        HttpErrorCode::Dns,
        HttpErrorCode::Connect,
        HttpErrorCode::Tls,
    ] {
        let gateway = everyone();
        gateway.borrow_mut().fails = Some(code);
        assert_eq!(
            refused(native(&gateway, PLANNER, &["send", "reviewer", "hi"])),
            format!("nothing was sent to reviewer: the request did not go out ({code})\n")
        );
        assert_eq!(
            refused(native(&gateway, PLANNER, &["read", "1"])),
            format!("could not read mail 1: the request did not go out ({code})\n")
        );
    }
}

#[test]
fn a_status_the_gateway_gives_is_its_refusal_and_any_other_leaves_it_open() {
    let gateway = everyone();
    let instead = |status, body, words: &[&str]| {
        gateway.borrow_mut().instead = Some((status, body));
        refused(built(&gateway, PLANNER, words))
    };
    let send: &[&str] = &["send", "reviewer", "hi"];
    let busy = "the mailbox could not be used; try again later";
    for (status, body, words, said) in [
        (
            503,
            busy,
            send,
            "nothing was sent to reviewer: the gateway answered 503: the mailbox could not be used; try again later\n",
        ),
        (
            401,
            "",
            send,
            "nothing was sent to reviewer: the gateway answered 401\n",
        ),
        (
            502,
            "Bad Gateway",
            send,
            "the mail to reviewer may or may not have been sent: an unexpected answer came back (HTTP 502). Sending it again could deliver it twice\n",
        ),
        (
            503,
            busy,
            &["list"],
            "could not list your mail: the gateway answered 503: the mailbox could not be used; try again later\n",
        ),
        (
            502,
            "",
            &["list"],
            "an unexpected answer came back (HTTP 502); run `mail list` again, which is safe\n",
        ),
        (
            404,
            "ask who you can write to from a turn or a job",
            &["who"],
            "could not check who you can write to: the gateway answered 404: ask who you can write to from a turn or a job\n",
        ),
        (
            503,
            busy,
            &["read", "1"],
            "could not read mail 1: the gateway answered 503: the mailbox could not be used; try again later\n",
        ),
        (
            502,
            "",
            &["read", "1"],
            "an unexpected answer came back (HTTP 502), and `mail list` may no longer show mail 1; run `mail read 1` again, which is safe\n",
        ),
    ] {
        assert_eq!(instead(status, body, words), said);
    }
    for words in [&["list"][..], &["who"], &["read", "1"]] {
        let reason = instead(200, "<html>", words);
        assert!(
            reason.starts_with("the answer could not be read ("),
            "{reason}"
        );
        assert!(reason.contains("again, which is safe"), "{reason}");
    }
}

#[test]
fn a_full_mailbox_refuses_until_some_is_read() {
    let gateway = everyone();
    for _ in 0..100 {
        done(native(&gateway, PLANNER, &["send", "reviewer", "more"]));
    }
    let send = || built(&gateway, PLANNER, &["send", "reviewer", "one more"]);
    assert_eq!(
        refused(send()),
        "the mailbox of reviewer is full of unread mail, so nothing was sent; send this again after some is read\n"
    );
    done(native(&gateway, REVIEWER, &["read", "1"]));
    assert_eq!(done(send()), "stored for reviewer\n");
}

#[test]
fn a_mail_that_cannot_be_sent_is_refused_before_it_is_proposed() {
    let limit = "\"".repeat(8 * 1024 / 2 - 1);
    assert!(parse(&["send", "reviewer", &limit], false).is_ok());
    let over = limit + "a";
    for (words, piped, said) in [
        (
            vec!["send", "reviewer", " \n"],
            false,
            "the mail has no text; put it in quotes after the name",
        ),
        (
            vec!["send", "reviewer", &over],
            false,
            "the mail is over 8192 bytes as JSON; shorten it",
        ),
        (
            vec!["send", "reviewer", "see"],
            true,
            "mail send reads no stdin; put the whole text in quotes after the name",
        ),
    ] {
        assert_eq!(refused(parse(&words, piped).unwrap_err()), said);
    }
    // A loop over `mail list` pipes into the commands inside it.
    assert!(parse(&["read", "17"], true).is_ok());
    assert!(
        refused(parse(&["send", "reviewer", "which", "release"], false).unwrap_err())
            .contains("in quotes")
    );
}

fn help(words: &[&str]) -> String {
    done(parse(words, false).unwrap_err())
}

#[test]
fn the_first_help_page_is_small_and_says_what_mail_costs_and_gives() {
    let page = help(&["--help"]);
    assert!(page.len() < 1024, "{} bytes", page.len());
    for words in [
        "Mail wakes nobody",
        "in minutes or in days",
        "survives restarts",
        "its own access",
        "in this reply a subagent is quicker",
    ] {
        assert!(page.contains(words), "{words}: {page}");
    }
    for verb in ["who", "send", "list", "read"] {
        assert!(page.contains(&format!("\n  {verb}  ")), "{verb}: {page}");
    }
}

#[test]
fn the_example_in_the_send_page_runs() {
    let page = help(&["send", "--help"]);
    let example = page
        .lines()
        .find_map(|line| line.strip_prefix("Example: mail send reviewer "))
        .expect("an example");
    let gateway = everyone();
    let text = example.trim_matches('"');
    done(built(&gateway, PLANNER, &["send", "reviewer", text]));
}
