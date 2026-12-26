# Reaching outside the program

Files, web services, other programs, dates, and text patterns: what an
ordinary program needs from the world around it.
[examples/real/weather](../examples/real/weather) uses most of it in three
files: it reads a config, asks a web service about each city, and writes a
report.

```powershell
fgx run main.fgx --allow fs.read:.,fs.write:out,net:api.open-meteo.com -- config.json out/report.md
```

## What a run may reach

A plain `fgx run` touches nothing and repeats exactly: no files, no network,
a clock that counts from 0. `--allow` names what a run is given:

| `--allow` | Gives |
| --- | --- |
| `fs.read`, `fs.write` | every file |
| `fs.read:data`, `fs.write:out` | files under one folder, links and `..` followed first |
| `net:api.example.com` | HTTP to that host; `net:host:8080` for one port |
| `run:git` | starting that program |
| `env:TOKEN` | reading that environment variable |
| `capsules` | running foreign capsules' code |
| `ai:claude`, `ai:codex/MODEL` | asking that AI, as [asking an AI](asking_ai.md) describes |

Separate several with commas, or repeat the option. `--allow` also gives the
run the real clock. It works for `fgx run` and `fgx notebook run`, and
`fgx build --exe` makes it part of the program
([built_programs.md](built_programs.md#what-it-may-reach)).

Two kinds of trouble are kept apart:

- What can happen to any program is an `Err` it handles: `notes.txt: not
  found`, a host that does not answer.
- Reaching for what the run was not given stops it, and names the option:
  `this run may not reach github.com; add --allow net:github.com`.

A function still declares what it touches, so reading its header is enough to
know: `effects [fs.read, network.http]`.

## Files

```fgx
fn load(path: str) -> Result[Vec[Item], str] effects [fs.read, alloc]:
    let text: str = read_file(path)?
    return from_json[Vec[Item]](text)
```

`read_file`, `write_file`, `append_file`, `read_bytes`, `write_bytes`,
`list_dir`, `make_dir`, and `remove_file` give a `Result`; `file_exists` and
`dir_exists` a `bool`. Names in a folder come sorted, and errors are worded
alike on every system.

## JSON

`from_json[T](text)` reads JSON as the program's own type, and `to_json(value)`
writes it. The type is written in the call, so what is read is on the page.

| Type | JSON |
| --- | --- |
| a struct | an object; a field it does not have is passed over |
| `Option[T]` | `null`, or the value; a field left out is `None` |
| `Vec[T]`, `[T; N]` | a list |
| `Map[str, T]` | an object; its keys come in order of name |
| an enum | `"Plain"`, or `{"Sized": 3}` for a variant with a value |
| `Result[T, E]` | `{"ok": …}` or `{"err": …}` |
| numbers, `bool`, `str` | themselves; a number must fit its type |

What does not fit says where: `cities[0].latitude: expected a number, found
"1"`. A type JSON has no form for, such as a function, is refused by `fgx
check`. To pick out one thing without a type, `json_get(text, "user.roles[0]")`
gives an `Option[str]`.

## Web services

```fgx
import std.http

fn latest(repo: str) -> Result[str, str] effects [network.http, alloc]:
    let page: HttpResponse = http_get(f"https://api.github.com/repos/{repo}/releases/latest")?
    let body: str = http_ok(page)?
    return json_get(body, "tag_name").ok_or("no tag_name")
```

`std.http` is a module written in Forgentex, so it is imported:

- `http_get(url)` and `http_post_json(url, json)`;
- `http_request(method, url, headers, body)` for the rest;
- each gives an `HttpResponse` with `status`, `headers` (names in lower case),
  and `body`; a status such as 404 is a response, not an `Err`;
- `http_ok(response)` is the body, or an `Err` unless the status is 2xx.

Redirects are followed, up to five, only to hosts the run may reach, and
`authorization` and `cookie` headers are not carried to another host. A
request takes at most two minutes and 64 MB, and the body is UTF-8 text.
Requests are made by the system's `curl`, which Windows, macOS, and most Linux
systems have, with the machine's certificates and proxy settings; a header is
never on its command line.

## Other programs

```fgx
import std.process

fn version() -> Result[str, str] effects [process.run, alloc]:
    let done: ProgramOutput = run_program("git", ["--version"])?
    return Ok(done.out.trim())
```

`run_program(program, arguments)` runs a program to its end and gives its
`status`, `out`, and `err`; `run_program_with` also gives it input. No shell
reads the arguments, so a space or `;` in one is only text. The program sees
the basic variables a program needs, such as `PATH`, and those `--allow env:`
named, and no others.

## Dates

`time_format(time_now_ms(), "%Y-%m-%d %H:%M")` writes an instant and
`time_parse("2026-12-26", "%Y-%m-%d")` reads one, as an `Option[i64]`. An
instant is milliseconds since 1970 in UTC, and every date is UTC.
`time_sleep_ms(500)` waits.

## Patterns

```fgx
"tel 67-123".match_first("\\d+-\\d+")          # Some("67-123")
"2026-12-26".match_replace("(\\d+)-(\\d+)-(\\d+)", "$3.$2.$1")
```

`matches`, `match_first`, `match_all`, `match_groups`, and `match_replace` take
a regular expression: `. [a-z] \d \w \s ^ $ \b ( ) | * + ? {2,5}`, lazy
repeats, and `(?i)` and `(?m)` at the start. Every pattern takes time in
proportion to the text, so none can hang a program; that is why there is no
look-around or back-reference. A pattern written in the call is checked by
`fgx check`.
