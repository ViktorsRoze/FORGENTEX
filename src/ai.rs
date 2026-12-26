//! Asking an AI from a running program: `ask[T](prompt)`.
//!
//! Forgentex has no model and holds no key. It runs a program that is signed
//! in already, Claude Code, Codex, or Google Antigravity, or one the user
//! names, puts the prompt on its standard input, and reads the answer. Each is
//! started with its tools off, in an empty folder: it can answer and do
//! nothing else.
//!
//! What a run may do is in its command line: who is asked (`--allow
//! ai:claude/opus`), how many tokens it may use (`--ai-budget`), and a file of
//! replies (`--ai-replies`). What that file holds is not asked again, so a
//! test, or a second run, costs nothing and repeats exactly.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::interp::JsonValue;

/// Tokens a run may use when it does not say.
pub const DEFAULT_BUDGET: u64 = 100_000;
/// Requests of one `ask_all` that are under way at a time.
const AT_ONCE: usize = 4;
const PATIENCE: Duration = Duration::from_secs(300);
const REPLIES_FORMAT: &str = "forgentex.ai_replies.v1";

const SYSTEM: &str = "You answer requests that a computer program makes. The program reads your answer, so give exactly what is asked for and nothing around it.";

/// Antigravity has no switch that turns its tools off, so every action they
/// could take is denied.
const ANTIGRAVITY_SETTINGS: &str = r#"{"permissions":{"deny":["read_file(*)","write_file(*)","command(*)","read_url(*)","execute_url(*)","mcp(*)"]}}"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Claude,
    Codex,
    Google,
    /// A program that reads a prompt and prints an answer.
    Own,
}

/// Who a run asks.
#[derive(Clone, Debug)]
pub struct Agent {
    kind: Kind,
    name: String,
    model: Option<String>,
    program: PathBuf,
    args: Vec<String>,
}

/// An answer, and the tokens it took both ways.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub answer: String,
    pub tokens: u64,
}

impl Agent {
    /// The agent `ai:NAME` or `ai:NAME/MODEL` names, if its program is here.
    pub fn named(spec: &str) -> Result<Self, String> {
        let (name, model) = match spec.split_once('/') {
            Some((name, model)) => (name, Some(model)),
            None => (spec, None),
        };
        let kind = match name {
            "claude" => Kind::Claude,
            "codex" => Kind::Codex,
            "google" | "antigravity" => Kind::Google,
            _ => {
                let here = installed();
                return Err(format!(
                    "name the AI to ask: ai:claude, ai:codex, or ai:google, with a model if you like, ai:claude/opus{}",
                    if here.is_empty() {
                        "; none of them is installed here".to_string()
                    } else {
                        format!("; installed here: {}", here.join(", "))
                    }
                ));
            }
        };
        // A model's name, and not an option to the program.
        let plain = |model: &str| {
            model.starts_with(|ch: char| ch.is_ascii_alphanumeric())
                && model
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || "._:-[]/".contains(ch))
        };
        if let Some(model) = model.filter(|model| !plain(model)) {
            return Err(format!("'{model}' is not a model's name"));
        }
        let program = find_program(kind).ok_or_else(|| {
            format!("{name} is not installed: its program is neither on PATH nor where its VS Code extension puts it")
        })?;
        Ok(Self {
            kind,
            name: name.to_string(),
            model: model.map(str::to_string),
            program,
            args: Vec::new(),
        })
    }

    /// The program of `--ai-program "ollama run llama3"`.
    pub fn program(command: &str) -> Result<Self, String> {
        let mut words = command.split_whitespace().map(str::to_string);
        let program = words.next().ok_or("--ai-program needs a program to run")?;
        Ok(Self {
            kind: Kind::Own,
            name: program.clone(),
            model: None,
            program: program.into(),
            args: words.collect(),
        })
    }

    pub fn title(&self) -> String {
        match &self.model {
            Some(model) => format!("{} ({model})", self.name),
            None => self.name.clone(),
        }
    }

    /// Ask, and wait for the answer. `Err` is what the program said instead.
    pub fn ask(&self, prompt: &str) -> Result<Reply, String> {
        let folder = Scratch::new()?;
        let last_message = folder.0.join("answer.txt");
        let mut args = self.args.clone();
        let mut option = |parts: &[&str]| args.extend(parts.iter().map(|part| part.to_string()));
        match self.kind {
            Kind::Claude => option(&[
                "-p",
                "--output-format",
                "json",
                "--tools",
                "",
                "--no-session-persistence",
                "--system-prompt",
                SYSTEM,
            ]),
            Kind::Codex => {
                option(&["exec", "--ephemeral", "--skip-git-repo-check"]);
                option(&["-s", "read-only", "--json", "-o"]);
                option(&[&last_message.to_string_lossy()]);
            }
            Kind::Google => {
                option(&["--input-format", "stream-json"]);
                option(&["--output-format", "stream-json"]);
                option(&["--sandbox", "--no-server", "--disable-slash-commands"]);
                option(&["--settings", ANTIGRAVITY_SETTINGS]);
            }
            Kind::Own => {}
        }
        if let Some(model) = &self.model {
            option(&[
                if self.kind == Kind::Codex {
                    "-m"
                } else {
                    "--model"
                },
                model,
            ]);
        }
        let input = match self.kind {
            Kind::Google => format!(
                "{{\"event\":\"user\",\"message\":{{\"content\":{}}}}}\n",
                crate::json::string(prompt)
            ),
            Kind::Codex => format!("{SYSTEM}\n\n{prompt}"),
            _ => prompt.to_string(),
        };
        let said = run(&self.program, &args, &input, &folder.0)
            .map_err(|error| format!("{} did not run: {error}", self.name))?;
        self.read(&said, prompt, std::fs::read_to_string(&last_message).ok())
            .map_err(|error| format!("{}: {error}", self.name))
    }

    /// The answer in what the program printed.
    fn read(&self, said: &Said, prompt: &str, last: Option<String>) -> Result<Reply, String> {
        let events = said.out.lines().filter_map(|line| {
            let value = crate::interp::decode::read_json(line.trim()).ok()?;
            matches!(value, JsonValue::Object(_)).then_some(value)
        });
        let events = events.collect::<Vec<_>>();
        let of_type = |key: &str, wanted: &str| {
            events
                .iter()
                .rev()
                .find(|event| text(event, &[key]) == Some(wanted))
        };
        let gave_up = || {
            let words = if said.err.trim().is_empty() {
                &said.out
            } else {
                &said.err
            };
            let words = words.trim().lines().rev().take(3).collect::<Vec<_>>();
            match words.is_empty() {
                true => "it ended without an answer".to_string(),
                false => words.into_iter().rev().collect::<Vec<_>>().join(" "),
            }
        };
        match self.kind {
            Kind::Claude => {
                let result = of_type("type", "result").ok_or_else(gave_up)?;
                let answer = text(result, &["result"]).unwrap_or_default().to_string();
                let failed = matches!(at(result, &["is_error"]), Some(JsonValue::Bool(true)));
                if failed || !said.ok {
                    return Err(if answer.is_empty() { gave_up() } else { answer });
                }
                let used = [
                    "input_tokens",
                    "cache_creation_input_tokens",
                    "cache_read_input_tokens",
                    "output_tokens",
                ];
                let tokens = used
                    .iter()
                    .map(|part| count(result, &["usage", part]))
                    .sum();
                Ok(Reply { answer, tokens })
            }
            Kind::Codex => {
                let Some(answer) = last.filter(|_| said.ok) else {
                    let failure =
                        of_type("type", "turn.failed").or_else(|| of_type("type", "error"));
                    let why = failure.and_then(|event| {
                        text(event, &["error", "message"]).or_else(|| text(event, &["message"]))
                    });
                    return Err(why.map_or_else(gave_up, str::to_string));
                };
                let tokens = of_type("type", "turn.completed").map_or(0, |turn| {
                    count(turn, &["usage", "input_tokens"])
                        + count(turn, &["usage", "output_tokens"])
                });
                Ok(Reply { answer, tokens })
            }
            Kind::Google => {
                let result = of_type("event", "result")
                    .and_then(|event| at(event, &["result"]))
                    .ok_or_else(gave_up)?;
                if text(result, &["status"]) != Some("SUCCESS") || !said.ok {
                    return Err(text(result, &["error"]).map_or_else(gave_up, str::to_string));
                }
                Ok(Reply {
                    answer: text(result, &["response"]).unwrap_or_default().to_string(),
                    tokens: count(result, &["usage", "input_tokens"])
                        + count(result, &["usage", "output_tokens"]),
                })
            }
            Kind::Own if said.ok => Ok(Reply {
                // It does not say what it used, so this is an estimate.
                tokens: (crate::tokens::estimate(prompt) + crate::tokens::estimate(&said.out))
                    as u64,
                answer: said.out.clone(),
            }),
            Kind::Own => Err(gave_up()),
        }
    }
}

fn at<'v>(value: &'v JsonValue, path: &[&str]) -> Option<&'v JsonValue> {
    path.iter().try_fold(value, |value, key| match value {
        JsonValue::Object(fields) => fields.get(*key),
        _ => None,
    })
}

fn text<'v>(value: &'v JsonValue, path: &[&str]) -> Option<&'v str> {
    match at(value, path)? {
        JsonValue::String(text) => Some(text),
        _ => None,
    }
}

fn count(value: &JsonValue, path: &[&str]) -> u64 {
    match at(value, path) {
        Some(JsonValue::Int(number)) => u64::try_from(*number).unwrap_or(0),
        _ => 0,
    }
}

/// The names of the agents whose programs are here.
fn installed() -> Vec<&'static str> {
    [
        (Kind::Claude, "claude"),
        (Kind::Codex, "codex"),
        (Kind::Google, "google"),
    ]
    .into_iter()
    .filter(|(kind, _)| find_program(*kind).is_some())
    .map(|(_, name)| name)
    .collect()
}

/// An agent's program: on PATH, or where its VS Code extension installs it.
fn find_program(kind: Kind) -> Option<PathBuf> {
    let exe = std::env::consts::EXE_SUFFIX;
    let name = match kind {
        Kind::Claude => "claude",
        Kind::Codex => "codex",
        Kind::Google => "agy",
        Kind::Own => return None,
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path = std::env::split_paths(&path)
        .map(|folder| folder.join(format!("{name}{exe}")))
        .find(|file| file.is_file());
    if on_path.is_some() {
        return on_path;
    }
    let home = PathBuf::from(std::env::var_os(if cfg!(windows) {
        "USERPROFILE"
    } else {
        "HOME"
    })?);
    if kind == Kind::Google {
        let file = home.join(".gemini").join("bin").join(format!("agy{exe}"));
        return file.is_file().then_some(file);
    }
    let prefix = match kind {
        Kind::Claude => "anthropic.claude-code-",
        _ => "openai.chatgpt-",
    };
    let mut found = Vec::new();
    for editor in [".vscode", ".vscode-insiders", ".cursor"] {
        for folder in folders(&home.join(editor).join("extensions")) {
            if !folder.file_name()?.to_string_lossy().starts_with(prefix) {
                continue;
            }
            if kind == Kind::Claude {
                let bin = folder.join("resources").join("native-binary");
                found.push(bin.join(format!("claude{exe}")));
            } else {
                let bins = folders(&folder.join("bin")).into_iter();
                found.extend(bins.map(|bin| bin.join(format!("codex{exe}"))));
            }
        }
    }
    // Several versions stay installed for a while; the newest was put there
    // last.
    found.retain(|file| file.is_file());
    found.sort_by_key(|file| file.metadata().and_then(|about| about.modified()).ok());
    found.pop()
}

fn folders(parent: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(parent).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}

/// An empty folder to run in, removed afterwards, so that the program finds no
/// project to read.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        for _ in 0..64 {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("forgentex_ask_{}_{number}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            match std::fs::create_dir(&folder) {
                Ok(()) => return Ok(Self(folder)),
                // An earlier process with this one's number left it.
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("no folder to ask from: {error}")),
            }
        }
        Err("no folder to ask from: every name is taken".to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Said {
    ok: bool,
    out: String,
    err: String,
}

/// Run a program with text on its standard input, and read all it says.
fn run(program: &Path, args: &[String], input: &str, folder: &Path) -> Result<Said, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = input.to_string();
    // Each pipe has its own thread, so none can fill up and stop the others.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let reader = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let out = reader(Box::new(child.stdout.take().expect("piped")));
    let err = reader(Box::new(child.stderr.take().expect("piped")));
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if started.elapsed() > PATIENCE => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no answer in {} seconds", PATIENCE.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let _ = writer.join();
    Ok(Said {
        ok: status.success(),
        out: out.join().unwrap_or_default(),
        err: err.join().unwrap_or_default(),
    })
}

/// A reply kept in a file: what was asked for, and what came back.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Kept {
    ty: String,
    prompt: String,
    answer: String,
    by: String,
    tokens: u64,
}

#[derive(Debug, Default)]
struct Replies {
    file: Option<PathBuf>,
    kept: Vec<Kept>,
    /// Which have been given in this run: the same thing asked twice gets the
    /// two answers it got.
    given: Vec<bool>,
}

/// What one run may ask, and has asked.
#[derive(Debug)]
pub struct Session {
    agent: Option<Agent>,
    budget: u64,
    used: AtomicU64,
    asked: AtomicUsize,
    replies: Mutex<Replies>,
}

static SESSION: OnceLock<Session> = OnceLock::new();

/// This process's session, as its command line set it.
pub fn session() -> Option<&'static Session> {
    SESSION.get()
}

pub fn start_session(session: Session) {
    let _ = SESSION.set(session);
}

/// Says why an answer is not what was asked for, if it is not.
pub type Check<'c> = &'c (dyn Fn(&str) -> Result<(), String> + Sync);

/// Why nobody was asked. It stops the run: it is how it was started that is
/// wrong, and not what an AI said.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused {
    pub code: &'static str,
    pub message: String,
}

pub fn not_allowed() -> Refused {
    Refused {
        code: "ai_denied",
        message: "this run may not ask an AI; add `--allow ai:claude`, or `--ai-replies FILE` for answers that are kept".to_string(),
    }
}

impl Session {
    pub fn new(
        agent: Option<Agent>,
        budget: Option<u64>,
        replies: Option<&Path>,
    ) -> Result<Self, String> {
        let mut kept = Vec::new();
        if let Some(file) = replies {
            match std::fs::read_to_string(file) {
                Ok(source) => {
                    kept = read_replies(&source)
                        .map_err(|error| format!("{}: {error}", file.display()))?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound && agent.is_some() => {}
                Err(error) => return Err(format!("{}: {error}", file.display())),
            }
        }
        Ok(Self {
            agent,
            budget: budget.unwrap_or(DEFAULT_BUDGET),
            used: AtomicU64::new(0),
            asked: AtomicUsize::new(0),
            replies: Mutex::new(Replies {
                given: vec![false; kept.len()],
                file: replies.map(Path::to_path_buf),
                kept,
            }),
        })
    }

    /// A kept answer to exactly this, if there is one left.
    fn recall(&self, ty: &str, prompt: &str) -> Option<String> {
        let mut replies = self.replies.lock().expect("replies");
        let mut places = replies.kept.iter().zip(&replies.given);
        let at =
            places.position(|(kept, given)| !given && kept.ty == ty && kept.prompt == prompt)?;
        replies.given[at] = true;
        Some(replies.kept[at].answer.clone())
    }

    fn keep(&self, kept: Kept) -> Result<(), Refused> {
        let mut replies = self.replies.lock().expect("replies");
        let Some(file) = replies.file.clone() else {
            return Ok(());
        };
        replies.kept.push(kept);
        replies.given.push(true);
        // Written each time, so a run that stops halfway has paid for what it
        // got once.
        std::fs::write(&file, write_replies(&replies.kept)).map_err(|error| Refused {
            code: "ai_replies",
            message: format!("could not keep a reply in {}: {error}", file.display()),
        })
    }

    /// Ask for a `ty`, `expected` in words. `check` says why an answer is not
    /// one, if it is not; the agent is then told, once.
    /// The outer error stops the run, and the inner one is the program's.
    pub fn ask(
        &self,
        ty: &str,
        prompt: &str,
        expected: &str,
        check: Check<'_>,
    ) -> Result<Result<String, String>, Refused> {
        let not_one = |why: &str| format!("the answer does not fit {ty}: {why}");
        if let Some(answer) = self.recall(ty, prompt) {
            return Ok(match check(&answer) {
                Ok(()) => Ok(answer),
                Err(why) => Err(not_one(&why)),
            });
        }
        let Some(agent) = &self.agent else {
            let start = prompt.chars().take(60).collect::<String>();
            return Err(Refused {
                code: "ai_reply_missing",
                message: format!(
                    "no kept reply as {ty} to \"{start}\"; run once with `--allow ai:claude` to ask for it"
                ),
            });
        };
        let mut request = format!("{prompt}{expected}");
        let mut tokens = 0;
        for attempt in 0..2 {
            let used = self.used.load(Ordering::SeqCst);
            if used >= self.budget {
                return Err(Refused {
                    code: "ai_budget_spent",
                    message: format!(
                        "this run has used {used} tokens and was given {}; give it more with `--ai-budget`",
                        self.budget
                    ),
                });
            }
            let reply = match agent.ask(&request) {
                Ok(reply) => reply,
                Err(error) => return Ok(Err(error)),
            };
            self.asked.fetch_add(1, Ordering::SeqCst);
            self.used.fetch_add(reply.tokens, Ordering::SeqCst);
            tokens += reply.tokens;
            let fits = check(&reply.answer);
            if let (Err(why), 0) = (&fits, attempt) {
                request = format!(
                    "{prompt}{expected}\n\nYou answered:\n\n{}\n\nThat does not fit: {why}. Answer again, whole and corrected.",
                    reply.answer.trim()
                );
                continue;
            }
            self.keep(Kept {
                ty: ty.to_string(),
                prompt: prompt.to_string(),
                answer: reply.answer.clone(),
                by: agent.title(),
                tokens,
            })?;
            return Ok(match fits {
                Ok(()) => Ok(reply.answer),
                Err(why) => Err(not_one(&why)),
            });
        }
        unreachable!("the second attempt returns")
    }

    /// Ask several things at once, and give the answers in the order asked.
    pub fn ask_all(
        &self,
        ty: &str,
        prompts: &[String],
        expected: &str,
        check: Check<'_>,
    ) -> Result<Vec<Result<String, String>>, Refused> {
        let next = AtomicUsize::new(0);
        let answers = prompts.iter().map(|_| Mutex::new(None)).collect::<Vec<_>>();
        std::thread::scope(|scope| {
            for _ in 0..AT_ONCE.min(prompts.len()) {
                scope.spawn(|| loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some(prompt) = prompts.get(at) else {
                        return;
                    };
                    let answer = self.ask(ty, prompt, expected, check);
                    // Nothing more is asked once one is refused.
                    if answer.is_err() {
                        next.store(prompts.len(), Ordering::SeqCst);
                    }
                    *answers[at].lock().expect("answer") = Some(answer);
                });
            }
        });
        let mut found = Vec::with_capacity(prompts.len());
        let answers = answers
            .into_iter()
            .map(|answer| answer.into_inner().expect("answer"))
            .collect::<Vec<_>>();
        if let Some(refused) = answers
            .iter()
            .position(|answer| matches!(answer, Some(Err(_))))
        {
            let refused = answers.into_iter().nth(refused).flatten();
            return Err(refused.and_then(Result::err).expect("it was refused"));
        }
        for answer in answers {
            found.push(answer.expect("each was asked")?);
        }
        Ok(found)
    }

    /// What was asked in this run, for a line at its end.
    pub fn summary(&self) -> Option<String> {
        let asked = self.asked.load(Ordering::SeqCst);
        let agent = self.agent.as_ref().filter(|_| asked > 0)?;
        Some(format!(
            "asked {} {asked} time{}, {} tokens of {}",
            agent.title(),
            if asked == 1 { "" } else { "s" },
            self.used.load(Ordering::SeqCst),
            self.budget
        ))
    }
}

fn read_replies(source: &str) -> Result<Vec<Kept>, String> {
    let value = crate::interp::decode::read_json(source)?;
    if text(&value, &["format"]) != Some(REPLIES_FORMAT) {
        return Err(format!("not a file of kept replies ({REPLIES_FORMAT})"));
    }
    let Some(JsonValue::Array(replies)) = at(&value, &["replies"]) else {
        return Err("it has no list of replies".to_string());
    };
    replies
        .iter()
        .enumerate()
        .map(|(index, reply)| {
            let part = |name: &str| {
                text(reply, &[name])
                    .map(str::to_string)
                    .ok_or_else(|| format!("reply {} has no {name}", index + 1))
            };
            Ok(Kept {
                ty: part("type")?,
                prompt: part("prompt")?,
                answer: part("answer")?,
                by: part("by").unwrap_or_default(),
                tokens: count(reply, &["tokens"]),
            })
        })
        .collect()
}

fn write_replies(kept: &[Kept]) -> String {
    let string = crate::json::string;
    let replies = kept.iter().map(|kept| {
        format!(
            "    {{\n      \"type\": {},\n      \"prompt\": {},\n      \"answer\": {},\n      \"by\": {},\n      \"tokens\": {}\n    }}",
            string(&kept.ty),
            string(&kept.prompt),
            string(&kept.answer),
            string(&kept.by),
            kept.tokens
        )
    });
    let replies = replies.collect::<Vec<_>>().join(",\n");
    format!("{{\n  \"format\": \"{REPLIES_FORMAT}\",\n  \"replies\": [\n{replies}\n  ]\n}}\n")
}

/// The JSON in an answer: all of it, or what is in its code fence, since a
/// model that is asked for JSON alone may still wrap it.
pub fn json_in(answer: &str) -> &str {
    let answer = answer.trim();
    let Some((_, fenced)) = answer.split_once("```") else {
        return answer;
    };
    let body = fenced.split_once('\n').map_or(fenced, |(_, body)| body);
    body.split_once("```").map_or(body, |(body, _)| body).trim()
}
