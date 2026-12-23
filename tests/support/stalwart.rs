//! The real mail server, run from the binary at `STALWART_BIN` on loopback in a folder of its own
//! and stopped when the test ends.

use std::{
    collections::hash_map::RandomState,
    fs::{self, File},
    hash::BuildHasher,
    net::TcpListener,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use dekopon_provider_sdk::provider::{Request, Response};
use serde_json::{Value, json};

/// The address the provider is given for it, which this file maps to the loopback port.
pub const ORIGIN: &str = "https://mail.example";
pub const DOMAIN: &str = "agents.example.test";

pub struct Server {
    folder: PathBuf,
    port: u16,
    password: String,
    process: Option<Child>,
    http: ureq::Agent,
}

impl Server {
    /// A server with these agents' accounts. It relays nothing, so mail to a domain it doesn't
    /// hold is refused. Its limits are as shipped.
    pub fn with(agents: &[(&str, &str)]) -> Self {
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|free| free.local_addr())
            .unwrap()
            .port();
        let password = format!("{:016x}", RandomState::new().hash_one(port));
        // The server is given this path as an argument, which every process here can read.
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("stalwart-{}-{port}", std::process::id()));
        fs::create_dir_all(folder.join("data")).unwrap();
        let mut server = Self {
            folder,
            port,
            password,
            process: None,
            http: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(Duration::from_secs(20)))
                .build()
                .into(),
        };
        server.set_up();
        for (agent, person) in agents {
            server.open_account(agent, person);
        }
        server
    }

    fn set_up(&mut self) {
        let port = self.port.to_string();
        // A server without a configuration listens on this port alone and waits to be given one.
        self.start(&[("STALWART_RECOVERY_MODE_PORT", &port)]);
        let store = json!({
            "@type": "RocksDb", "path": format!("{}/data/", self.folder.display()),
            "blobSize": 4096, "bufferSize": 67_108_864, "cacheSize": 67_108_864,
        });
        self.configure(
            "x:Bootstrap/set",
            json!({ "update": { "singleton": {
                "defaultHostname": "mail.example.test", "defaultDomain": "example.test",
                "requestTlsCertificate": false, "generateDkimKeys": false,
                "dataStore": store, "blobStore": { "@type": "Default" },
                "searchStore": { "@type": "Default" }, "inMemoryStore": { "@type": "Default" },
                "directory": { "@type": "Internal" }, "dnsServer": { "@type": "Manual" },
                "tracer": {
                    "@type": "Stdout", "enable": true, "level": "info",
                    "ansi": false, "multiline": false, "buffered": true,
                },
            } } }),
        );
        // It makes its default listeners, SMTP among them, only if it starts with none.
        self.start(&[
            ("STALWART_RECOVERY_MODE", "1"),
            ("STALWART_RECOVERY_MODE_PORT", &port),
        ]);
        self.configure(
            "x:NetworkListener/set",
            json!({ "create": { "new": {
                "name": "http", "protocol": "http", "bind": { format!("127.0.0.1:{port}"): true },
                "useTls": false, "implicitTls": false,
            } } }),
        );
        self.configure(
            "x:MtaStageRcpt/set",
            json!({ "update": { "singleton": {
                "allowRelaying": { "match": {}, "else": "false" },
            } } }),
        );
        self.start(&[]);
    }

    /// Starts the server, after stopping it if it runs.
    fn start(&mut self, environment: &[(&str, &str)]) {
        self.stop();
        let log = File::options()
            .create(true)
            .append(true)
            .open(self.folder.join("log"))
            .unwrap();
        let binary = std::env::var_os("STALWART_BIN").expect("STALWART_BIN, the server's binary");
        self.process = Some(
            Command::new(binary)
                .arg("--config")
                .arg(self.folder.join("config.json"))
                .current_dir(&self.folder)
                .env_clear()
                .env("HOME", &self.folder)
                .env("STALWART_HOSTNAME", "mail.example.test")
                .env(
                    "STALWART_RECOVERY_ADMIN",
                    format!("admin:{}", self.password),
                )
                .envs(environment.iter().copied())
                .stdin(Stdio::null())
                .stderr(log.try_clone().unwrap())
                .stdout(log)
                .spawn()
                .unwrap(),
        );
        let until = Instant::now() + Duration::from_secs(60);
        let session = Request::new("GET", format!("{ORIGIN}/jmap/session")).unwrap();
        while !self
            .ask("admin", &self.password, &session)
            .is_ok_and(|answer| answer.status == 200)
        {
            assert!(Instant::now() < until, "no answer from Stalwart: {}", {
                fs::read_to_string(self.folder.join("log")).unwrap()
            });
            sleep(Duration::from_millis(50));
        }
    }

    fn stop(&mut self) {
        if let Some(mut process) = self.process.take() {
            // It writes what it was told to its store before it answers, so a kill loses nothing.
            process.kill().unwrap();
            process.wait().unwrap();
        }
    }

    fn configure(&self, method: &str, arguments: Value) -> Value {
        self.jmap("admin", &self.password, method, arguments)
    }

    fn jmap(&self, login: &str, password: &str, method: &str, arguments: Value) -> Value {
        let using = [
            "urn:ietf:params:jmap:core",
            "urn:ietf:params:jmap:mail",
            "urn:ietf:params:jmap:submission",
        ];
        let request = Request::new("POST", format!("{ORIGIN}/jmap"))
            .unwrap()
            .with_body(
                json!({ "using": using, "methodCalls": [[method, arguments, "0"]] }).to_string(),
            );
        let answer = self.ask(login, password, &request).unwrap();
        let mut answer: Value = serde_json::from_slice(&answer.body).unwrap();
        let answer = answer["methodResponses"][0].take();
        assert_eq!(answer[0], method, "{answer}");
        for refused in ["notCreated", "notUpdated"] {
            assert!(answer[1][refused].is_null(), "{answer}");
        }
        answer[1].clone()
    }

    fn open_account(&self, agent: &str, person: &str) {
        let name = format!("{person}.{DOMAIN}");
        let known = self.configure("x:Domain/get", json!({ "ids": null }));
        let domain = known["list"]
            .as_array()
            .unwrap()
            .iter()
            .find(|domain| domain["name"] == *name)
            .cloned()
            .unwrap_or_else(|| {
                let made = json!({ "create": { "new": { "name": name } } });
                self.configure("x:Domain/set", made)["created"]["new"].clone()
            });
        self.configure(
            "x:Account/set",
            json!({ "create": { "new": {
                "@type": "User", "name": agent, "domainId": domain["id"],
                "credentials": { "0": { "@type": "Password", "secret": self.password } },
            } } }),
        );
    }

    /// Puts mails from this address straight into the agent's inbox.
    pub fn deposit(&self, (agent, person): (&str, &str), from: &str, texts: &[String]) {
        let login = format!("{agent}@{person}.{DOMAIN}");
        let get = Request::new("GET", format!("{ORIGIN}/jmap/session")).unwrap();
        let session = self.ask(&login, &self.password, &get).unwrap();
        let session: Value = serde_json::from_slice(&session.body).unwrap();
        let account = &session["primaryAccounts"]["urn:ietf:params:jmap:mail"];
        let folders = self.jmap(
            &login,
            &self.password,
            "Mailbox/get",
            json!({ "accountId": account, "ids": null }),
        );
        let inbox = folders["list"]
            .as_array()
            .unwrap()
            .iter()
            .find(|folder| folder["role"] == "inbox")
            .unwrap()["id"]
            .as_str()
            .unwrap();
        let mails: serde_json::Map<String, Value> = (0..)
            .zip(texts)
            .map(|(index, text)| {
                let mail = json!({
                    "mailboxIds": { inbox: true },
                    "from": [{ "email": from }],
                    "subject": text,
                    "textBody": [{ "partId": "text", "type": "text/plain" }],
                    "bodyValues": { "text": { "value": text } },
                });
                (format!("mail{index}"), mail)
            })
            .collect();
        self.jmap(
            &login,
            &self.password,
            "Email/set",
            json!({ "accountId": account, "create": mails }),
        );
    }

    /// Hands on a request with this agent's own password, where the broker would add its token.
    pub fn answer(&self, (agent, person): (&str, &str), request: &Request) -> Response {
        self.ask(
            &format!("{agent}@{person}.{DOMAIN}"),
            &self.password,
            request,
        )
        .unwrap()
    }

    fn ask(&self, login: &str, password: &str, request: &Request) -> Result<Response, ureq::Error> {
        let path = request.uri.strip_prefix(ORIGIN).unwrap();
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let basic = format!(
            "Basic {}",
            BASE64_STANDARD.encode(format!("{login}:{password}"))
        );
        let mut answer = match request.method.as_str() {
            "GET" => self.http.get(url).header("authorization", basic).call()?,
            "POST" => self
                .http
                .post(url)
                .header("authorization", basic)
                .header("content-type", "application/json")
                .send(&request.body[..])?,
            method => panic!("the provider sent a {method}"),
        };
        Ok(Response {
            status: answer.status().as_u16(),
            headers: Vec::new(),
            body: answer.body_mut().read_to_vec()?,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
        if std::thread::panicking() {
            // A second panic would hide the first.
            let log = fs::read_to_string(self.folder.join("log"));
            eprintln!(
                "Stalwart's log: {}",
                log.unwrap_or_else(|error| error.to_string())
            );
            if let Err(error) = fs::remove_dir_all(&self.folder) {
                eprintln!("{} is left behind: {error}", self.folder.display());
            }
        } else {
            fs::remove_dir_all(&self.folder).unwrap();
        }
    }
}
