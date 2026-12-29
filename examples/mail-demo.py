"""Check the mail example and run a scripted direct message on loopback."""

import argparse
import base64
import hashlib
import json
import os
import shutil
import signal
import subprocess
import tempfile
import threading
import time
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from textwrap import indent

EXAMPLES = Path(__file__).resolve().parent
COMMANDS = (
    'mail who; mail send reviewer "Check the notes."; '
    'mail send writer "Check the notes."; mail send reviewer@bob "Check the notes."'
)


def run(*args):
    subprocess.run(args, check=True, timeout=30)


def base64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def disposable_keys():
    run("openssl", "genrsa", "-out", "signing.pem", "-F4", "2048")
    modulus = subprocess.check_output(
        ["openssl", "rsa", "-in", "signing.pem", "-noout", "-modulus"], timeout=10
    )
    # RFC 7638 thumbprint of the public RSA key (-F4 selects exponent 65537).
    n = bytes.fromhex(modulus.decode().split("=")[1])
    public = dict(e="AQAB", kty="RSA", n=base64url(n))
    canonical = json.dumps(public, sort_keys=True, separators=(",", ":")).encode()
    public.update(kid=base64url(hashlib.sha256(canonical).digest()), alg="RS256")
    Path("jwks.json").write_text(json.dumps({"keys": [public]}))

    run("openssl", "genrsa", "-out", "tls.pem", "2048")
    run(
        "openssl", "req", "-x509", "-key", "tls.pem", "-days", "1", "-subj", "/CN=localhost",
        "-addext", "subjectAltName=DNS:localhost", "-addext", "basicConstraints=CA:FALSE",
        "-out", "cert.pem",
    )


def configure(core, across):
    fragments = core / "examples/providers/gateway-control"
    shutil.copyfile(EXAMPLES.parent / "mail-provider.wasm", "mail-provider.wasm")
    for name in ("agents.yaml", "gateway.yaml", "broker.yaml", "secrets.yaml"):
        template = (EXAMPLES / name).read_text().replace("DEMO_UID", str(os.getuid()))
        Path(name).write_text(template.replace("DEMO_DIR", str(Path.cwd())))
    bindings = (fragments / "mail-bindings.yaml").read_text()
    with open("secrets.yaml", "a") as out:
        out.write(indent(bindings.replace("gateway.example", "localhost:18443"), "      "))

    policy = (fragments / "mail.cedar").read_text()
    if not across:
        # Leave both actions on the recipient forbid.
        start = policy.index('@id("planner-sends-mail")')
        end = policy.index("};", start)
        action = ', Dekopon::Action::"mail.send-across"'
        at = policy.index(action, start, end)
        policy = policy[:at] + policy[at + len(action):]
    Path("mail.cedar").write_text(policy + """
@id("demo-prompt")
permit(principal == Dekopon::Principal::"alice",
       action == Dekopon::Action::"agent.prompt", resource)
when { context.via == "dekopon-gatewayd" && context.agent == "planner"
    && context has conversation && context.conversation.kind == "directMessage" };
""")


class ScriptedModel(BaseHTTPRequestHandler):
    """Ask the gateway to run one fixed script, then show its result."""

    timeout = 10

    def do_POST(self):
        size = int(self.headers["Content-Length"])
        if not 0 < size <= 1024 * 1024:
            self.send_error(413)
            return
        body = self.rfile.read(size)
        message = json.loads(body)["messages"][-1]
        if message["role"] == "tool":
            self.server.result = message["content"]
            print(self.server.result, flush=True)
            delta = {"content": "Done."}
            finish = "stop"
        else:
            call = {"name": "bash", "arguments": json.dumps({"command": COMMANDS})}
            tool = {"index": 0, "id": "demo", "type": "function", "function": call}
            delta = {"tool_calls": [tool]}
            finish = "tool_calls"
        chunk = {"choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        self.wfile.write(f"data: {json.dumps(chunk)}\n\ndata: [DONE]\n\n".encode())


@contextmanager
def serve(name, socket):
    with open(name + ".log", "w") as log, subprocess.Popen(
        ["dekopon-" + name + "d", "--config", name + ".yaml"], stdout=log
    ) as process:
        try:
            deadline = time.monotonic() + 10
            while not Path(socket).is_socket():
                if process.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"{name} did not start: {Path(log.name).read_text()}")
                time.sleep(0.05)
            yield
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                raise


def exercise(across):
    with HTTPServer(("127.0.0.1", 18444), ScriptedModel) as model:
        model.result = ""
        threading.Thread(target=model.serve_forever, daemon=True).start()
        try:
            with serve("broker", "broker.sock"), serve("gateway", "chat.sock"):
                run(
                    "dekopon-gatewayd", "fauxlack", "post", "--socket", str(Path.cwd() / "chat.sock"),
                    "--from", "alice", "--in", "dalice", "Check mail",
                )
        finally:
            model.shutdown()
    listing, stored, _ = model.result.partition("stored for reviewer.")
    if not stored:
        raise SystemExit("Local delivery to reviewer failed. See the command output above.")
    listed = [line.split()[0] for line in listing.splitlines() if line.strip()]
    expected = ["reviewer", "reviewer@bob"] if across else ["reviewer"]
    if listed != expected:
        raise SystemExit(f"mail who listed {listed}, expected {expected}")
    for result in (
        "denied: a rule here refuses POST /v1/mail/send/writer",
        "stored for reviewer@bob." if across else "mail.send-across isn't granted",
    ):
        if result not in model.result:
            raise SystemExit(f"Missing mail result: {result}")


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("core", type=Path, help="path to the dekopon checkout")
parser.add_argument("--across", action="store_true", help="keep the cross-person permit")
args = parser.parse_args()
core = args.core.resolve()
os.umask(0o077)
signal.signal(signal.SIGTERM, signal.default_int_handler)
with tempfile.TemporaryDirectory() as directory:
    os.chdir(directory)
    path = os.environ["PATH"]
    os.environ.clear()
    os.environ.update(PATH=path, HOME=directory)
    disposable_keys()
    configure(core, args.across)
    run("dekopon-gatewayd", "check", "gateway.yaml")
    run("dekopon-brokerd", "check", "--materialized", "broker.yaml")
    exercise(args.across)
