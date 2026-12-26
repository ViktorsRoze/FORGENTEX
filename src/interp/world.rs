//! What a program reaches outside itself, for the everyday built-ins: files,
//! HTTP, and other programs.
//!
//! Two kinds of trouble are kept apart. What can happen to any program — a
//! file that is not there, a host that does not answer — comes back as an
//! `Err` the program handles. Reaching for what the run was not given is a
//! mistake in how it was started, and stops it, naming the option to add.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::*;

/// The most of a response or of a program's output that is kept.
const MAX_OUTPUT: u64 = 64 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

/// What went wrong with one operation, for the program, or what stops the run.
type Outcome<T> = Result<Result<T, String>, String>;

/// A file error in the words every system shares, so a program behaves the
/// same on each.
fn file_error(path: &str, error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound => format!("{path}: not found"),
        ErrorKind::PermissionDenied => format!("{path}: permission denied"),
        ErrorKind::AlreadyExists => format!("{path}: already exists"),
        ErrorKind::InvalidData => format!("{path}: not UTF-8 text"),
        _ => format!("{path}: {error}"),
    }
}

/// A path as a scope compares it: absolute, with links followed as far as
/// the path exists, and refusing a `..` below that.
fn settled(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut missing = Vec::new();
    let mut at = absolute.as_path();
    loop {
        match at.canonicalize() {
            Ok(mut found) => {
                found.extend(missing.iter().rev());
                return Ok(found);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let (Some(name), Some(parent)) = (at.file_name(), at.parent()) else {
                    return Err(error);
                };
                missing.push(name.to_os_string());
                at = parent;
            }
            Err(error) => return Err(error),
        }
    }
}

impl IoContext {
    /// Whether a path is inside what was granted: anywhere for `fs.read`, or
    /// under one of the folders for `fs.read:data`.
    pub(super) fn within_scope(&self, path: &str, write: bool) -> Result<(), String> {
        let capability = if write { "fs.write" } else { "fs.read" };
        let Some(scopes) = self.scopes.get(capability) else {
            return Ok(());
        };
        let place = settled(Path::new(path)).map_err(|error| file_error(path, &error))?;
        let inside = scopes
            .iter()
            .filter_map(|scope| settled(scope).ok())
            .any(|scope| place.starts_with(scope));
        if inside {
            Ok(())
        } else {
            Err(format!(
                "{path} is outside the {capability} this run was given; add `--allow {capability}:{path}`"
            ))
        }
    }

    /// Do one file operation if the run may.
    fn on_file<T>(
        &self,
        op: &str,
        path: &str,
        write: bool,
        work: impl FnOnce(&Path) -> std::io::Result<(T, usize)>,
    ) -> Outcome<T> {
        let capability = if write { "fs.write" } else { "fs.read" };
        if !self.grants.contains(capability) {
            self.record(op, path, 0, "deny");
            return Err(trap(
                "io_denied",
                format!("this run may not do that to {path}; add `--allow {capability}`"),
            ));
        }
        let resolved = self
            .resolve_path_allow_missing(path, write, true)
            .map_err(|error| {
                self.record(op, path, 0, "deny");
                trap("io_denied", error)
            })?;
        match work(&resolved) {
            Ok((value, bytes)) => {
                self.record(op, path, bytes, "allow");
                Ok(Ok(value))
            }
            Err(error) => {
                self.record(op, path, 0, "error");
                Ok(Err(file_error(path, &error)))
            }
        }
    }

    pub(super) fn read_whole(&self, path: &str) -> Outcome<Vec<u8>> {
        // An application's budget is in the older reader; a missing file is
        // told apart before it.
        if self.policy.is_some() {
            if let Err(error) = self.on_file("stat", path, false, |file| {
                std::fs::metadata(file).map(|_| ((), 0))
            })? {
                return Ok(Err(error));
            }
            return self.read_bytes(path).map(Ok);
        }
        self.on_file("read", path, false, |file| {
            std::fs::read(file).map(|bytes| {
                let size = bytes.len();
                (bytes, size)
            })
        })
    }

    pub(super) fn write_whole(&self, path: &str, bytes: &[u8], append: bool) -> Outcome<()> {
        self.check_budget("write", path, bytes.len(), true)?;
        let written = self.on_file("write", path, true, |file| {
            if append {
                std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(file)?
                    .write_all(bytes)?;
            } else {
                std::fs::write(file, bytes)?;
            }
            Ok(((), bytes.len()))
        })?;
        if written.is_ok() {
            self.add_budget(bytes.len(), true);
        }
        Ok(written)
    }

    /// The names in a folder, sorted, so a run does not depend on the disk's
    /// order.
    pub(super) fn names_in(&self, path: &str) -> Outcome<Vec<String>> {
        self.on_file("list", path, false, |folder| {
            let mut names = Vec::new();
            for entry in std::fs::read_dir(folder)? {
                names.push(entry?.file_name().to_string_lossy().into_owned());
            }
            names.sort();
            let count = names.len();
            Ok((names, count))
        })
    }

    pub(super) fn is_there(&self, path: &str, folder: bool) -> Result<bool, String> {
        self.on_file("stat", path, false, |place| {
            Ok((
                if folder {
                    place.is_dir()
                } else {
                    place.is_file()
                },
                0,
            ))
        })
        .map(|found| found.unwrap_or(false))
    }

    pub(super) fn make_folder(&self, path: &str) -> Outcome<()> {
        self.on_file("make_dir", path, true, |folder| {
            std::fs::create_dir_all(folder).map(|()| ((), 0))
        })
    }

    pub(super) fn remove(&self, path: &str) -> Outcome<()> {
        self.on_file("remove", path, true, |file| {
            std::fs::remove_file(file).map(|()| ((), 0))
        })
    }
}

// ---------------------------------------------------------------- HTTP

/// The parts of a URL that decide whether it may be asked.
struct Address {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Address {
    fn parse(url: &str) -> Result<Self, String> {
        let bad = |why: &str| format!("'{url}' is not a web address: {why}");
        if url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
            return Err(bad("it has a space or a control character in it"));
        }
        let (scheme, rest) = url
            .split_once("://")
            .ok_or_else(|| bad("it starts with http:// or https://"))?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(bad("it starts with http:// or https://"));
        }
        let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
        if authority.contains('@') {
            return Err(bad(
                "a name or password goes in a header, not in the address",
            ));
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.contains(']') => (
                host,
                Some(
                    port.parse::<u16>()
                        .map_err(|_| bad("its port is not a number"))?,
                ),
            ),
            _ => (authority, None),
        };
        if host.is_empty() {
            return Err(bad("it names no host"));
        }
        Ok(Self {
            scheme,
            host: host.to_ascii_lowercase(),
            port,
        })
    }

    fn port(&self) -> u16 {
        self.port
            .unwrap_or(if self.scheme == "https" { 443 } else { 80 })
    }
}

/// The address a redirect leads to, from the page it was on.
fn redirected(from: &str, location: &str) -> String {
    if location.contains("://") {
        return location.to_string();
    }
    let (scheme, rest) = from.split_once("://").unwrap_or(("https", from));
    if let Some(other) = location.strip_prefix("//") {
        return format!("{scheme}://{other}");
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    if location.starts_with('/') {
        return format!("{scheme}://{authority}{location}");
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let folder = path.rfind('/').map_or("/", |at| &path[..=at]);
    format!("{scheme}://{authority}{folder}{location}")
}

/// One value of curl's config file, quoted.
fn curl_quoted(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

struct Response {
    status: i64,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl NetContext {
    fn may_ask(&self, address: &Address) -> Result<(), String> {
        let host = &address.host;
        if self.allowed(host) || self.allowed(&format!("{host}:{}", address.port())) {
            return Ok(());
        }
        self.record("http", host, 0, 0, "deny");
        Err(trap(
            "net_denied",
            format!("this run may not reach {host}; add `--allow net:{host}`"),
        ))
    }

    /// One request and its response: `[status, body, name, value, ...]`. A
    /// redirect is followed only to a host the run may reach, and leaves the
    /// `authorization` and `cookie` headers behind when the host changes.
    pub(super) fn http_exchange(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: &str,
    ) -> Outcome<Vec<String>> {
        if method.is_empty() || !method.bytes().all(|byte| byte.is_ascii_uppercase()) {
            return Ok(Err(format!(
                "'{method}' is not a request method; it is a word in capitals, such as GET"
            )));
        }
        for (name, value) in headers {
            let named = !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte));
            if !named || value.chars().any(|ch| ch.is_control() && ch != '\t') {
                return Ok(Err(format!("'{name}' is not a header that can be sent")));
            }
        }
        let mut url = url.to_string();
        let mut method = method.to_string();
        let mut body = body.to_string();
        let mut headers = headers.to_vec();
        for _ in 0..=MAX_REDIRECTS {
            let address = match Address::parse(&url) {
                Ok(address) => address,
                Err(error) => return Ok(Err(error)),
            };
            self.may_ask(&address)?;
            let response = match curl(&method, &url, &headers, &body) {
                Ok(response) => response,
                Err(error) => {
                    self.record("http", &address.host, body.len(), 0, "error");
                    return Ok(Err(format!("{method} {url}: {error}")));
                }
            };
            self.record(
                "http",
                &address.host,
                body.len(),
                response.body.len(),
                "allow",
            );
            let location = response
                .headers
                .iter()
                .find(|(name, _)| name == "location")
                .map(|(_, value)| value.clone());
            if let (301 | 302 | 303 | 307 | 308, Some(location)) = (response.status, location) {
                let next = redirected(&url, &location);
                // A page that moved after a POST is fetched, as browsers do;
                // 307 and 308 ask for the same request again.
                if response.status < 307 && method != "GET" && method != "HEAD" {
                    method = "GET".to_string();
                    body.clear();
                }
                let same = Address::parse(&next)
                    .is_ok_and(|next| next.host == address.host && next.port() == address.port());
                if !same {
                    headers.retain(|(name, _)| {
                        !["authorization", "cookie"].contains(&name.to_ascii_lowercase().as_str())
                    });
                }
                url = next;
                continue;
            }
            let Ok(text) = String::from_utf8(response.body) else {
                return Ok(Err(format!(
                    "{method} {url}: the response is not UTF-8 text"
                )));
            };
            let mut parts = vec![response.status.to_string(), text];
            for (name, value) in response.headers {
                parts.extend([name, value]);
            }
            return Ok(Ok(parts));
        }
        Ok(Err(format!(
            "{method} {url}: more than {MAX_REDIRECTS} redirects"
        )))
    }
}

/// Ask with the system's curl, which has the certificates and the proxy
/// settings the machine is set up with. The request goes in on standard
/// input, so a secret in a header is in no process list.
fn curl(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &str,
) -> Result<Response, String> {
    let mut config = vec![
        "silent".to_string(),
        "show-error".to_string(),
        "include".to_string(),
        "globoff".to_string(),
        "path-as-is".to_string(),
        format!("url = {}", curl_quoted(url)),
        "proto = \"=http,https\"".to_string(),
        "connect-timeout = 15".to_string(),
        "max-time = 120".to_string(),
        "user-agent = \"forgentex\"".to_string(),
        // Without it a long body waits for a server that may not answer.
        "header = \"Expect:\"".to_string(),
    ];
    if method == "HEAD" {
        config.push("head".to_string());
    } else {
        config.push(format!("request = {}", curl_quoted(method)));
    }
    for (name, value) in headers {
        config.push(format!(
            "header = {}",
            curl_quoted(&format!("{name}: {value}"))
        ));
    }
    if !body.is_empty() {
        config.push(format!("data-raw = {}", curl_quoted(body)));
    }
    let mut command = Command::new("curl");
    command.args(["-q", "--config", "-"]);
    let done = exchange(command, format!("{}\n", config.join("\n")).as_bytes()).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "HTTP needs curl, which Windows, macOS, and most Linux systems have; it was not found"
                .to_string()
        } else {
            error.to_string()
        }
    })?;
    if done.status != 0 {
        let said = String::from_utf8_lossy(&done.err);
        let said = said.trim().trim_start_matches("curl: ").to_string();
        return Err(if said.is_empty() {
            format!("curl exited with {}", done.status)
        } else {
            said
        });
    }
    read_response(&done.out)
}

/// The last response in curl's output: a proxy's or a `100 Continue` may come
/// before it.
fn read_response(output: &[u8]) -> Result<Response, String> {
    let mut rest = output;
    loop {
        let end = rest
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .ok_or("the response has no headers")?;
        let head = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = &rest[end + 4..];
        let mut lines = head.split("\r\n");
        let first = lines.next().unwrap_or_default();
        let status = first
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse::<i64>().ok())
            .ok_or("the response has no status")?;
        let interim = (100..200).contains(&status) || first.contains("Connection established");
        if interim && rest.starts_with(b"HTTP/") {
            continue;
        }
        return Ok(Response {
            status,
            headers: lines
                .filter_map(|line| line.split_once(':'))
                .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_string()))
                .collect(),
            body: rest.to_vec(),
        });
    }
}

// ---------------------------------------------------------------- programs

/// The variables a started program needs to work at all. The rest of the
/// environment, where secrets are, is not passed on.
const BASIC_ENVIRONMENT: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "SYSTEMDRIVE",
    "PROGRAMFILES",
    "PROGRAMDATA",
    "APPDATA",
    "LOCALAPPDATA",
    "USERPROFILE",
    "HOME",
    "USER",
    "LOGNAME",
    "TEMP",
    "TMP",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "TERM",
];

impl host::Host {
    /// Run a program the run may start and wait for it:
    /// `[exit status, output, error output]`.
    pub(super) fn program_exchange(
        &self,
        program: &str,
        arguments: &[String],
        input: &str,
    ) -> Outcome<Vec<String>> {
        if !self.may_run(program) {
            return Err(trap(
                "program_denied",
                format!("this run may not start {program}; add `--allow run:{program}`"),
            ));
        }
        let mut command = Command::new(program);
        command.args(arguments).env_clear();
        for (name, value) in std::env::vars_os() {
            let known = name.to_str().is_some_and(|name| {
                BASIC_ENVIRONMENT.contains(&name.to_ascii_uppercase().as_str())
                    || self.env_get(name).is_ok()
            });
            if known {
                command.env(name, value);
            }
        }
        Ok(match exchange(command, input.as_bytes()) {
            Ok(done) => Ok(vec![
                done.status.to_string(),
                String::from_utf8_lossy(&done.out).into_owned(),
                String::from_utf8_lossy(&done.err).into_owned(),
            ]),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(format!("{program}: not found"))
            }
            Err(error) => Err(format!("{program}: {error}")),
        })
    }
}

struct Finished {
    status: i32,
    out: Vec<u8>,
    err: Vec<u8>,
}

/// Start a program, give it its input, and take everything it writes. The
/// three streams move at once, so neither side waits on a full pipe.
fn exchange(mut command: Command, input: &[u8]) -> std::io::Result<Finished> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let (out, err) = std::thread::scope(|scope| {
        scope.spawn(move || {
            // A program that ends without reading its input is no error.
            let _ = stdin.write_all(input);
        });
        let err = scope.spawn(move || {
            let mut kept = Vec::new();
            let _ = stderr.take(MAX_OUTPUT).read_to_end(&mut kept);
            kept
        });
        let mut out = Vec::new();
        let read = stdout.take(MAX_OUTPUT + 1).read_to_end(&mut out);
        let out = read.map(|_| out);
        if out.as_ref().is_ok_and(|out| out.len() as u64 > MAX_OUTPUT) {
            let _ = child.kill();
        }
        (out, err.join().unwrap_or_default())
    });
    let status = child.wait()?;
    let out = out?;
    if out.len() as u64 > MAX_OUTPUT {
        return Err(std::io::Error::other("it gave more than 64 MB"));
    }
    Ok(Finished {
        status: status.code().unwrap_or(-1),
        out,
        err,
    })
}
