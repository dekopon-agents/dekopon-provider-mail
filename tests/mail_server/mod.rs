//! `store: stalwart`: against the real server where a test is ignored by default, and against
//! answers recorded from it for what the real one can't be made to do.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use dekopon_provider_sdk::provider::{HttpError, HttpErrorCode, Request, Response};
use serde_json::{Value, json};

use crate::{
    contract::{BOBS, Mail, PLANNER, REVIEWER, arrived, conforms, done, list, refused},
    everyone,
    gateway::{self, Gateway},
    host::{Exchange, Host, failed, parse},
    stalwart::{DOMAIN, ORIGIN, Server},
};

fn settings() -> Value {
    json!({
        "origin": gateway::ORIGIN,
        "store": "stalwart",
        "mailOrigin": ORIGIN,
        "mailDomain": DOMAIN,
    })
}

/// The real server, with the gateway's stand-in beside it for `mail who`.
struct Real {
    server: Rc<Server>,
    host: Host,
    /// Loses the answer to every request that has this in it.
    loses: Rc<Cell<Option<&'static str>>>,
}

fn real() -> Real {
    let server = Rc::new(Server::with(&[PLANNER, REVIEWER, BOBS]));
    let loses = Rc::new(Cell::new(None));
    let (gateway, mail, lost) = (everyone(), Rc::clone(&server), Rc::clone(&loses));
    let host = Host::new(settings(), move |caller, capability, request| {
        if !request.uri.starts_with(ORIGIN) {
            return gateway.borrow_mut().answer(caller, capability, request);
        }
        let answer = mail.answer(caller, &request);
        let said = format!("{} {}", request.uri, String::from_utf8_lossy(&request.body));
        match lost.get() {
            Some(part) if said.contains(part) => Err(failed(HttpErrorCode::Timeout)),
            Some(_) | None => Ok(answer),
        }
    });
    Real {
        server,
        host,
        loses,
    }
}

#[test]
#[ignore = "needs the mail server's binary at STALWART_BIN"]
fn the_real_server_keeps_the_store_contract() {
    let Real { host, .. } = real();
    let mail: Mail = &|who, words| host.built(who, words);
    conforms(mail);
}

#[test]
#[ignore = "needs the mail server's binary at STALWART_BIN"]
fn the_real_server_refuses_the_mail_over_its_hourly_limit_and_the_sender_is_told() {
    let Real { host, .. } = real();
    let send = || host.built(PLANNER, &["send", "reviewer", "more"]);
    let sent = (0..60)
        .take_while(|_| {
            let printed = send();
            let went = printed.status == 0;
            if went {
                assert_eq!(done(printed), "sent to reviewer\n");
            } else {
                assert_eq!(
                    refused(printed),
                    "over the mail server's sending limit, so nothing was sent to reviewer; try again later\n"
                );
            }
            went
        })
        .count();
    assert!((1..60).contains(&sent), "{sent}");
    arrived(&|who, words| host.built(who, words), REVIEWER, sent);
}

#[test]
#[ignore = "needs the mail server's binary at STALWART_BIN"]
fn the_real_server_gets_a_mail_once_when_an_answer_is_lost() {
    let Real { host, loses, .. } = real();
    let mail: Mail = &|who, words| host.native(who, words);
    let send = |part| {
        loses.set(Some(part));
        let reason = refused(mail(PLANNER, &["send", "reviewer", "Once."]));
        loses.set(None);
        reason
    };
    for before in ["/jmap/session", "Identity/get"] {
        assert_eq!(
            send(before),
            "nothing was sent to reviewer: no answer came back (timeout)\n"
        );
    }
    assert_eq!(
        send("EmailSubmission/set"),
        "the mail to reviewer may or may not have been sent: no answer came back (timeout). Sending it again could deliver it twice\n"
    );
    let listed = arrived(mail, REVIEWER, 1);
    done(mail(PLANNER, &["send", "reviewer", "Twice."]));
    assert_eq!(arrived(mail, REVIEWER, 2)[0], listed[0]);

    let read = ["read", &*listed[0].id];
    loses.set(Some("Email/set"));
    let reason = refused(mail(REVIEWER, &read));
    assert!(
        reason.contains(&format!(
            "run `mail read {}` again, which is safe",
            listed[0].id
        )),
        "{reason}"
    );
    loses.set(None);
    assert_eq!(list(mail, REVIEWER).len(), 1);
    assert!(done(mail(REVIEWER, &read)).contains("\n\nOnce.\n\n"));
}

#[test]
#[ignore = "needs the mail server's binary at STALWART_BIN"]
fn mail_that_no_agent_wrote_is_shown_as_what_it_is_and_hides_nothing() {
    let Real { host, server, .. } = real();
    let mail: Mail = &|who, words| host.built(who, words);
    let texts = |text: &str, count| vec![text.to_owned(); count];
    server.deposit(REVIEWER, "MAILER-DAEMON@mail.example", &texts("Failed.", 1));
    server.deposit(REVIEWER, "boss@elsewhere.example", &texts("Hello.", 1));
    let agent = format!("planner@alice.{DOMAIN}");
    server.deposit(REVIEWER, &agent, &texts("One of many.", 101));

    let listing = done(mail(REVIEWER, &["list"]));
    assert_eq!(listing.matches("  mail server  ").count(), 1, "{listing}");
    assert_eq!(
        listing
            .matches("  outsider boss@elsewhere.example  ")
            .count(),
        1,
        "{listing}"
    );
    assert_eq!(listing.matches("  planner  ").count(), 98, "{listing}");
    assert!(
        listing.ends_with("\nand 3 more; read some of these to list them\n"),
        "{listing}"
    );
    assert_eq!(done(mail(REVIEWER, &["list", "--count"])), "103\n");

    for (from, text) in [
        ("mail server", "Failed."),
        ("outsider boss@elsewhere.example", "Hello."),
    ] {
        let line = listing.lines().find(|line| line.contains(from)).unwrap();
        let fields: Vec<&str> = line.split("  ").collect();
        assert_eq!(
            done(mail(REVIEWER, &["read", fields[0]])),
            format!("from {from}, sent {}\n\n{text}\n", fields[2])
        );
    }
}

fn answer(status: u16, body: impl ToString) -> Result<Response, HttpError> {
    Ok(Response {
        status,
        headers: Vec::new(),
        body: body.to_string().into_bytes(),
    })
}

fn answers(answers: &[(&str, Value)]) -> Result<Response, HttpError> {
    let answers: Vec<Value> = (0..)
        .zip(answers)
        .map(|(id, (name, answer))| json!([name, answer, id.to_string()]))
        .collect();
    answer(
        200,
        json!({ "methodResponses": answers, "sessionState": "s" }),
    )
}

fn session(username: &str) -> Result<Response, HttpError> {
    answer(
        200,
        json!({
            "username": username,
            "primaryAccounts": { "urn:ietf:params:jmap:mail": "c" },
            "apiUrl": "https://mail.example/jmap/",
        }),
    )
}

fn planner() -> Result<Response, HttpError> {
    session("planner@alice.agents.example.test")
}

fn folders() -> (&'static str, Value) {
    let folder = |id, role| json!({ "id": id, "role": role });
    let list = [
        folder("a", "inbox"),
        folder("d", "drafts"),
        json!({"id": "f", "role": null}),
    ];
    ("Mailbox/get", json!({ "accountId": "c", "list": list }))
}

fn looked_up() -> Result<Response, HttpError> {
    let identity = json!({ "id": "b", "email": "planner@alice.agents.example.test" });
    answers(&[folders(), ("Identity/get", json!({ "list": [identity] }))])
}

fn drafted() -> (&'static str, Value) {
    (
        "Email/set",
        json!({ "created": { "draft": { "id": "eaaaaab" } }, "notCreated": null }),
    )
}

fn submitted() -> (&'static str, Value) {
    (
        "EmailSubmission/set",
        json!({ "created": { "send": { "id": "x" } } }),
    )
}

fn status(delivered: &str, reply: &str) -> (&'static str, Value) {
    let status = json!({ "reviewer@alice.agents.example.test": {
        "delivered": delivered, "smtpReply": reply, "displayed": "unknown",
    } });
    (
        "EmailSubmission/get",
        json!({ "list": [{ "id": "x", "deliveryStatus": status }] }),
    )
}

/// A server that gives these answers in order, and must be asked for each.
fn scripted(script: Vec<Result<Response, HttpError>>) -> Host {
    let script = RefCell::new(script.into_iter());
    Host::new(settings(), move |_, _, request| {
        assert!(request.uri.starts_with(ORIGIN), "{}", request.uri);
        script.borrow_mut().next().expect("one request fewer")
    })
}

const SEND: [&str; 3] = ["send", "reviewer", "hi"];

#[test]
fn a_send_says_what_the_server_says_became_of_it() {
    let refusal = |method: &'static str, id: &str, problem: Value| {
        (method, json!({ "notCreated": { id: problem } }))
    };
    let over = json!({ "type": "overQuota", "description": "Too many." });
    let no_draft = refusal(
        "EmailSubmission/set",
        "send",
        json!({ "type": "invalidProperties" }),
    );
    let maybe = |what: &str| {
        format!(
            "the mail to reviewer may or may not have been sent: {what}. Sending it again could deliver it twice\n"
        )
    };
    let nobody = "nobody reads mail at reviewer, so nothing was sent; an agent has a mailbox once it has had a turn with mail. `mail who` lists who you can write to\n";
    let limit =
        "over the mail server's sending limit, so nothing was sent to reviewer; try again later\n";
    for (last, said) in [
        (
            answers(&[drafted(), submitted(), status("no", "550 5.1.1 Mailbox does not exist.")]),
            nobody.to_owned(),
        ),
        (
            answers(&[drafted(), submitted(), status("no", "550 5.7.1 Relay not allowed.")]),
            nobody.to_owned(),
        ),
        (
            answers(&[
                drafted(),
                submitted(),
                status("no", "452 4.4.5 Rate limit exceeded, try again later."),
            ]),
            limit.to_owned(),
        ),
        (
            answers(&[
                drafted(),
                refusal("EmailSubmission/set", "send", over.clone()),
                ("EmailSubmission/get", json!({ "list": [] })),
            ]),
            limit.to_owned(),
        ),
        (
            answers(&[drafted(), submitted(), status("no", "554 5.7.1 Rejected.")]),
            "nothing was sent to reviewer: the mail server refused it: 554 5.7.1 Rejected.\n"
                .to_owned(),
        ),
        // The sender's own mailbox is full, so there is no draft to send.
        (
            answers(&[
                refusal("Email/set", "draft", over),
                no_draft,
                ("EmailSubmission/get", json!({ "list": [] })),
            ]),
            "nothing was sent to reviewer: the mail server answered overQuota: Too many\n"
                .to_owned(),
        ),
        (
            answers(&[
                drafted(),
                ("error", json!({ "type": "forbidden" })),
                ("EmailSubmission/get", json!({ "list": [] })),
            ]),
            "nothing was sent to reviewer: the mail server answered forbidden\n".to_owned(),
        ),
        (
            answers(&[
                drafted(),
                ("error", json!({ "type": "serverFail" })),
                ("EmailSubmission/get", json!({ "list": [] })),
            ]),
            maybe("the mail server answered serverFail"),
        ),
        (
            answers(&[
                drafted(),
                submitted(),
                ("EmailSubmission/get", json!({ "list": [] })),
            ]),
            maybe("the mail server did not say what became of it"),
        ),
        // It took the mail, and refuses only to say what became of it.
        (
            answers(&[
                drafted(),
                submitted(),
                ("error", json!({ "type": "forbidden", "description": "Not yours." })),
            ]),
            maybe("the mail server answered forbidden: Not yours"),
        ),
        (
            answers(&[drafted()]),
            maybe("the mail server did not say what became of it"),
        ),
        (
            answer(502, "Bad Gateway"),
            maybe("an unexpected answer came back (HTTP 502)"),
        ),
        (
            answer(401, r#"{"status":401,"detail":"You have to authenticate first."}"#),
            "nothing was sent to reviewer: the mail server answered 401: You have to authenticate first.\n"
                .to_owned(),
        ),
        (
            answer(429, "slow down"),
            "nothing was sent to reviewer: the mail server answered 429: slow down\n".to_owned(),
        ),
    ] {
        let host = scripted(vec![planner(), looked_up(), last]);
        assert_eq!(refused(host.built(PLANNER, &SEND)), said);
    }
    for reply in [
        "250 2.1.5 Queued",
        "Code: 250, Enhanced code: 2.1.5, Message: OK",
    ] {
        for delivered in ["queued", "yes", "unknown"] {
            let last = answers(&[drafted(), submitted(), status(delivered, reply)]);
            let host = scripted(vec![planner(), looked_up(), last]);
            assert_eq!(done(host.built(PLANNER, &SEND)), "sent to reviewer\n");
        }
    }
}

#[test]
fn a_send_that_could_not_look_up_its_account_was_not_sent() {
    let no_identity = answers(&[folders(), ("Identity/get", json!({ "list": [] }))]);
    let no_drafts = answers(&[
        ("Mailbox/get", json!({ "list": [] })),
        ("Identity/get", json!({ "list": [] })),
    ]);
    for (script, said) in [
        (
            vec![answer(500, "")],
            "an unexpected answer came back (HTTP 500)",
        ),
        (vec![answer(401, "")], "the mail server answered 401"),
        (
            vec![planner(), answer(502, "")],
            "an unexpected answer came back (HTTP 502)",
        ),
        (
            vec![planner(), no_identity],
            "this agent's account on the mail server has no identity for its own address",
        ),
        (
            vec![planner(), no_drafts],
            "this agent's account on the mail server has no drafts folder",
        ),
        (
            vec![session("planner@alice.other.test")],
            "the mail server knows this agent as planner@alice.other.test, which is no agent's address under the mailDomain setting, agents.example.test",
        ),
    ] {
        assert_eq!(
            refused(scripted(script).built(PLANNER, &SEND)),
            format!("nothing was sent to reviewer: {said}\n")
        );
    }
}

#[test]
fn a_send_the_broker_refuses_points_to_who() {
    let denied = || Err(failed(HttpErrorCode::Denied));
    for script in [
        vec![denied()],
        vec![planner(), denied()],
        vec![planner(), looked_up(), denied()],
    ] {
        assert_eq!(
            refused(scripted(script).native(PLANNER, &SEND)),
            "nothing was sent to reviewer; `mail who` lists who you can write to\n"
        );
    }
}

fn sent(words: &[&str]) -> (String, Request) {
    let (capability, input) = parse(words, false).unwrap();
    let last = answers(&[drafted(), submitted(), status("queued", "250 2.1.5 Queued")]);
    let host = scripted(vec![planner(), looked_up(), last]);
    let (printed, mut exchanges) = host.invoke(PLANNER, &capability, &input);
    done(printed);
    (capability, exchanges.pop().unwrap().0)
}

fn body(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

#[test]
fn a_send_is_one_plain_mail_to_one_reader() {
    // A policy can name the reader only of a request with exactly these fields.
    let (_, request) = sent(&[
        "send",
        "reviewer@bob",
        " Which release?\r\nThe notes name two.",
    ]);
    assert_eq!(
        (&*request.method, &*request.uri),
        ("POST", "https://mail.example/jmap")
    );
    let (from, to) = (
        "planner@alice.agents.example.test",
        "reviewer@bob.agents.example.test",
    );
    assert_eq!(
        body(&request),
        json!({
            "using": [
                "urn:ietf:params:jmap:core",
                "urn:ietf:params:jmap:mail",
                "urn:ietf:params:jmap:submission",
            ],
            "methodCalls": [
                ["Email/set", { "accountId": "c", "create": { "draft": {
                    "mailboxIds": { "d": true },
                    "keywords": { "$seen": true },
                    "from": [{ "email": from }],
                    "to": [{ "email": to }],
                    "subject": "Which release?",
                    "textBody": [{ "partId": "text", "type": "text/plain" }],
                    "bodyValues": { "text": { "value": " Which release?\r\nThe notes name two." } },
                } } }, "0"],
                ["EmailSubmission/set", { "accountId": "c", "create": { "send": {
                    "emailId": "#draft",
                    "identityId": "b",
                    "envelope": { "mailFrom": { "email": from }, "rcptTo": [{ "email": to }] },
                } } }, "1"],
                ["EmailSubmission/get", {
                    "accountId": "c", "ids": ["#send"], "properties": ["deliveryStatus"],
                }, "2"],
            ],
        })
    );
}

#[test]
fn the_largest_mail_to_the_longest_name_fits_what_the_broker_can_read() {
    let name = "a".repeat(128);
    // A control character is six bytes of JSON, in the first line as well.
    let text = "\u{1}".repeat((8 * 1024 - 2) / 6);
    let (_, request) = sent(&["send", &format!("{name}@{name}"), &text]);
    assert!(request.body.len() <= 16 * 1024, "{}", request.body.len());
    assert!(parse(&["send", "reviewer", &format!("{text}\u{1}")], false).is_err());
}

#[test]
fn who_asks_the_gateway_about_the_very_requests_send_makes() {
    let gateway = everyone();
    let behind = Rc::clone(&gateway);
    let host = Host::new(settings(), move |caller, capability, request| {
        assert!(request.uri.starts_with(gateway::ORIGIN), "{}", request.uri);
        behind.borrow_mut().answer(caller, capability, request)
    });
    assert_eq!(
        done(host.built(PLANNER, &["who"])),
        "reviewer      Reads release notes\nreviewer@bob  Reads Bob's notes\n"
    );
    let asked = std::mem::take(&mut gateway.borrow_mut().asked);
    assert_eq!(asked.len(), 2);
    for (name, (capability, mut asked)) in ["reviewer", "reviewer@bob"].into_iter().zip(asked) {
        // Only what the server hands out differs.
        let mut mail = body(&asked);
        for call in 0..3 {
            mail["methodCalls"][call][1]["accountId"] = json!("c");
        }
        mail["methodCalls"][0][1]["create"]["draft"]["mailboxIds"] = json!({ "d": true });
        mail["methodCalls"][1][1]["create"]["send"]["identityId"] = json!("b");
        asked.body = mail.to_string().into_bytes();
        assert_eq!((capability, asked), sent(&["send", name, "hello"]));
    }
}

#[test]
fn a_policy_on_the_reader_decides_who_is_listed() {
    let gateway: Rc<RefCell<Gateway>> = everyone();
    gateway.borrow_mut().allows = |_, request| {
        let body = String::from_utf8_lossy(&request.body);
        !request.uri.ends_with("/jmap") || body.contains(r#""reviewer@bob.agents.example.test""#)
    };
    let host = Host::new(settings(), move |caller, capability, request| {
        gateway.borrow_mut().answer(caller, capability, request)
    });
    assert_eq!(
        done(host.built(PLANNER, &["who"])),
        "reviewer@bob  Reads Bob's notes\n"
    );
}

#[test]
fn a_listing_keeps_the_order_of_arrival_whatever_order_the_mails_come_in() {
    let head = |id: &str| {
        json!({
            "id": id, "from": [{ "email": "reviewer@bob.agents.example.test" }],
            "receivedAt": "2026-01-02T03:04:05Z", "subject": id,
        })
    };
    let host = scripted(vec![
        planner(),
        answers(&[
            ("Email/query", json!({ "ids": ["e", "i", "m"], "total": 3 })),
            (
                "Email/get",
                json!({ "list": [head("m"), head("e"), head("i")] }),
            ),
        ]),
    ]);
    assert_eq!(
        done(host.built(PLANNER, &["list"])),
        "e  reviewer@bob  2026-01-02T03:04:05Z  e\n\
         i  reviewer@bob  2026-01-02T03:04:05Z  i\n\
         m  reviewer@bob  2026-01-02T03:04:05Z  m\n"
    );
}

#[test]
fn a_read_that_marks_nothing_says_so_and_a_failed_look_is_safe_to_repeat() {
    let mail = json!({
        "from": [{ "email": "reviewer@alice.agents.example.test" }],
        "receivedAt": "2026-01-02T03:04:05Z", "mailboxIds": { "a": true },
        "textBody": [{ "partId": "0", "type": "text/plain" }],
        "bodyValues": { "0": { "value": "hi" } },
    });
    let marked = json!({ "notUpdated": { "e": { "type": "forbidden" } } });
    let failing = || ("error", json!({ "type": "serverFail" }));
    let read: &[&str] = &["read", "e"];
    for (words, last, said) in [
        (
            read,
            answers(&[
                folders(),
                ("Email/get", json!({ "list": [mail] })),
                ("Email/set", marked),
            ]),
            "could not read mail e: the mail server answered forbidden\n",
        ),
        (
            read,
            answers(&[folders(), failing(), failing()]),
            "the mail server answered serverFail, and `mail list` may no longer show mail e; run `mail read e` again, which is safe\n",
        ),
        // It marked the mail, and refuses only to show it.
        (
            read,
            answers(&[
                folders(),
                ("error", json!({ "type": "forbidden" })),
                ("Email/set", json!({ "updated": { "e": null } })),
            ]),
            "the mail server answered forbidden, and `mail list` may no longer show mail e; run `mail read e` again, which is safe\n",
        ),
        (
            &["list"],
            answers(&[failing(), failing()]),
            "the mail server answered serverFail; run `mail list` again, which is safe\n",
        ),
        (
            &["list", "--count"],
            answers(&[failing()]),
            "the mail server answered serverFail; run `mail list` again, which is safe\n",
        ),
    ] {
        let host = scripted(vec![planner(), last]);
        assert_eq!(refused(host.built(PLANNER, words)), said);
    }
}

#[test]
fn a_read_shows_the_whole_text_or_says_that_some_is_missing() {
    let text = |id: Value| json!({ "partId": id, "type": "text/plain" });
    let image = json!({ "partId": "9", "type": "image/png" });
    let both = json!({ "1": { "value": "One. " }, "2": { "value": "Two." } });
    let one = json!({ "1": { "value": "One. " } });
    let whole = "from reviewer, sent 2026-01-02T03:04:05Z\n\nOne. Two.\n\nTo answer: mail send reviewer \"...\" (`mail who` shows whether you can)\n";
    let part = "the mail server left out part of the text, and `mail list` may no longer show mail e; run `mail read e` again, which is safe\n";
    for (parts, values, said) in [
        (
            vec![text(json!("1")), image, text(json!("2"))],
            &both,
            Ok(whole),
        ),
        (vec![text(json!("1")), text(json!("2"))], &one, Err(part)),
        (vec![text(json!("1")), text(Value::Null)], &both, Err(part)),
        (vec![text(json!("1"))], &json!({}), Err(part)),
    ] {
        let mail = json!({
            "from": [{ "email": "reviewer@alice.agents.example.test" }],
            "receivedAt": "2026-01-02T03:04:05Z", "mailboxIds": { "a": true },
            "textBody": parts, "bodyValues": values,
        });
        let host = scripted(vec![
            planner(),
            answers(&[
                folders(),
                ("Email/get", json!({ "list": [mail] })),
                ("Email/set", json!({ "updated": { "e": null } })),
            ]),
        ]);
        let printed = host.built(PLANNER, &["read", "e"]);
        match said {
            Ok(said) => assert_eq!(done(printed), said),
            Err(said) => assert_eq!(refused(printed), said),
        }
    }
}

#[test]
fn a_store_without_its_settings_names_every_one_it_needs() {
    let list = |settings: Value| {
        let host = Host::new(settings, |caller, capability, request| {
            everyone().borrow_mut().answer(caller, capability, request)
        });
        let (printed, exchanges): (_, Vec<Exchange>) =
            host.invoke(PLANNER, "mail.list", &json!({}));
        (printed, exchanges.len())
    };
    let origin = gateway::ORIGIN;
    for (settings, said) in [
        (
            json!({ "origin": origin, "store": "stalwart" }),
            "nothing was done: the provider's setting store: stalwart also needs mailOrigin and mailDomain\n",
        ),
        (
            json!({ "origin": origin, "store": "stalwart", "mailOrigin": ORIGIN }),
            "nothing was done: the provider's setting store: stalwart also needs mailDomain\n",
        ),
    ] {
        let (printed, requests) = list(settings);
        assert_eq!((refused(printed), requests), (said.to_owned(), 0));
    }
    // One setting moves mail back to the gateway, with the server's own left in place.
    let mut back = settings();
    back["store"] = json!("gateway");
    assert_eq!(done(list(back).0), "no unread mail\n");
}
