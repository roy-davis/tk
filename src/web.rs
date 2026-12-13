//! `tk serve`: a progress page on 127.0.0.1 that can also change tickets, unless `--read-only`.
//!
//! A tiny HTTP/1.1 server on std only. Every request reopens the store, so the
//! page sees changes made by agents, hand edits and `git pull` like the CLI does.
//! The Host header must name this server, so other web pages cannot read the
//! tickets through DNS rebinding.
//!
//! Writes: POST /api/tickets creates a ticket; POST /api/ticket/<id>/status, /note
//! and /edit change one. Any web page can send a request to 127.0.0.1, so a write
//! must pass three checks: its Origin is this server, it is JSON (which a cross-site
//! form cannot send), and it carries the token this server put in its own page at
//! start-up, which other sites cannot read.

use crate::fail;
use crate::model::{unfinished, Graph, Result};
use crate::render;
use crate::store::{self, Store};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const PAGE: &str = include_str!("web.html");
const MAX_BODY: usize = 256 * 1024;

struct Ctx {
    dir: PathBuf,
    port: u16,
    /// None with --read-only: the secret the page sends back with each write.
    token: Option<String>,
    page: String,
}

/// 32 hex characters from the OS random source; a hash of time and process as a fallback.
fn new_token() -> String {
    let mut buf = [0u8; 16];
    let random = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)).is_ok();
    if !random {
        use sha2::{Digest, Sha256};
        let seed = format!("{:?}{}{:p}", std::time::SystemTime::now(), std::process::id(), &buf);
        buf.copy_from_slice(&Sha256::digest(seed.as_bytes())[..16]);
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn serve(port: u16, open: bool, edit: bool) -> Result<()> {
    let dir = store::find_dir()
        .ok_or_else(|| fail!("No .tk/ folder in this directory or any parent. Run tk init in the project root."))?;
    Store::open_at(dir.clone())?;
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| fail!("Could not listen on 127.0.0.1:{port} ({e}). Run tk serve --port <another port>."))?;
    let actual = listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{actual}/");
    let token = edit.then(new_token);
    let page = PAGE.replace("{{TK_TOKEN}}", token.as_deref().unwrap_or(""));
    let mode = if edit { "editing allowed" } else { "read-only" };
    println!("Serving {} at {url} ({mode}). Press Ctrl-C to stop.", project_name(&dir));
    let _ = std::io::stdout().flush();
    if open {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let _ = std::process::Command::new(opener).arg(&url).spawn();
    }
    let ctx = std::sync::Arc::new(Ctx { dir, port: actual, token, page });
    for stream in listener.incoming().flatten() {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = handle(stream, &ctx);
        });
    }
    Ok(())
}

fn project_name(dir: &Path) -> String {
    dir.parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "tk".into())
}

fn handle(stream: TcpStream, ctx: &Ctx) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let (mut host, mut origin, mut ctype, mut token) = (String::new(), None, String::new(), String::new());
    let mut length: Option<usize> = None;
    let mut total = request.len();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        total += line.len();
        if total > 16 * 1024 {
            return respond(stream, 431, "text/plain", b"Headers too large");
        }
        if let Some((k, v)) = line.split_once(':') {
            let v = v.trim().to_string();
            match k.trim().to_ascii_lowercase().as_str() {
                "host" => host = v,
                "origin" => origin = Some(v),
                "content-type" => ctype = v,
                "content-length" => length = v.parse().ok(),
                "x-tk-token" => token = v,
                _ => {}
            }
        }
    }
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("");
    // Read a POST's body before any check can refuse it: closing a socket with unread data
    // resets the connection, and the client would lose the refusal.
    let mut body = Vec::new();
    if method == "POST"
        && let Some(len) = length.filter(|l| *l <= MAX_BODY)
    {
        body = vec![0u8; len];
        reader.read_exact(&mut body)?;
    }
    let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/").to_string();
    let port = ctx.port;

    let allowed = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !allowed.contains(&host) {
        return respond(stream, 403, "text/plain", b"Open this page at http://127.0.0.1 on the port tk serve printed");
    }

    if method == "POST" {
        let Some(expected) = &ctx.token else {
            return send_json(stream, 405, json!({ "error": "This page is read-only. Restart it without --read-only to change tickets." }));
        };
        let same_origin = origin.as_deref().is_some_and(|o| allowed.iter().any(|a| o == format!("http://{a}")));
        if !same_origin || !constant_eq(token.as_bytes(), expected.as_bytes()) {
            return send_json(stream, 403, json!({ "error": "This request did not come from this tk serve page. Reload the page and try again." }));
        }
        if !ctype.to_ascii_lowercase().starts_with("application/json") {
            return send_json(stream, 415, json!({ "error": "Send the ticket as JSON." }));
        }
        let Some(len) = length else {
            return send_json(stream, 411, json!({ "error": "Content-Length is required." }));
        };
        if len > MAX_BODY {
            return send_json(stream, 413, json!({ "error": "The ticket is larger than 256 KB. Shorten the brief." }));
        }
        let result = match path.strip_prefix("/api/ticket/").and_then(|p| p.rsplit_once('/')) {
            _ if path == "/api/tickets" => add_ticket(&ctx.dir, &body),
            _ if path == "/api/views" => save_views(&ctx.dir, &body),
            Some((id, "status")) => change_status(&ctx.dir, id, &body),
            Some((id, "note")) => add_note(&ctx.dir, id, &body),
            Some((id, "edit")) => edit(&ctx.dir, id, &body),
            _ => Err((404, "Not found".into())),
        };
        let (status, v) = match result {
            Ok(v) => (201, v),
            Err((code, msg)) => (code, json!({ "error": msg })),
        };
        return send_json(stream, status, v);
    }
    if method != "GET" && method != "HEAD" {
        return respond(stream, 405, "text/plain", b"Only GET, HEAD and POST are served");
    }

    let (status, ctype, body): (u16, &str, Vec<u8>) = match path.as_str() {
        "/" => (200, "text/html; charset=utf-8", ctx.page.as_bytes().to_vec()),
        "/api/state" => json_result(state(&ctx.dir).map(|mut v| {
            v["edit"] = json!(ctx.token.is_some());
            if ctx.token.is_some() {
                v["brief_template"] = json!(crate::TEMPLATE);
            }
            v
        })),
        p if p.starts_with("/api/ticket/") => json_result(ticket(&ctx.dir, &p["/api/ticket/".len()..])),
        _ => (404, "text/plain", b"Not found".to_vec()),
    };
    let body = if method == "HEAD" { Vec::new() } else { body };
    respond(stream, status, ctype, &body)
}

/// Compare without stopping at the first difference, so timing says nothing about the token.
fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn send_json(stream: TcpStream, status: u16, v: Value) -> std::io::Result<()> {
    respond(stream, status, "application/json", v.to_string().as_bytes())
}

type Reply = std::result::Result<Value, (u16, String)>;

fn parse(raw: &[u8]) -> std::result::Result<Value, (u16, String)> {
    serde_json::from_slice(raw).map_err(|e| (400, format!("The request is not valid JSON ({e}).")))
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A brief from a browser textarea: Windows line ends become \n, trailing space goes.
fn clean_body(s: String) -> String {
    s.replace("\r\n", "\n").trim_end().to_string()
}

fn list(v: &Value, k: &str) -> std::result::Result<Option<Vec<String>>, (u16, String)> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| x.as_str().map(str::to_string).ok_or((400, format!("{k} must list ticket codes or ids."))))
            .collect::<std::result::Result<_, _>>()
            .map(Some),
        Some(_) => Err((400, format!("{k} must list ticket codes or ids."))),
    }
}

fn open_store(dir: &Path) -> std::result::Result<Store, (u16, String)> {
    Store::open_at(PathBuf::from(dir)).map_err(|e| (500, e.0))
}

/// POST /api/ticket/<id>/status {status, note?}: the checks of tk start, done, cancel and reopen.
fn change_status(dir: &Path, raw_id: &str, raw: &[u8]) -> Reply {
    let v = parse(raw)?;
    let status = text(&v, "status").unwrap_or_default();
    let note = text(&v, "note").map(clean_body).filter(|n| !n.is_empty());
    // Undo of a move to open passes back the branch the ticket was held on.
    let branch = text(&v, "branch").map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
    let mut s = open_store(dir)?;
    let ((id, before, before_branch), g) = s
        .write(|c, g| {
            let id = g.resolve(raw_id)?;
            let before = g.get(id).status.clone();
            let before_branch = g.get(id).branch.clone();
            let waiting = g.active_blockers(id);
            if (status == "doing" || status == "done") && before != status && !waiting.is_empty() {
                let names: Vec<String> = waiting.iter().map(|b| g.name(*b)).collect();
                return Err(crate::fail!(
                    "{} is waiting for {}. Finish that first, or press Edit and remove it from Blocked by if it is not needed.",
                    g.name(id), names.join(", ")
                ));
            }
            crate::apply_status(c, g, id, &status)?;
            if let Some(b) = &branch
                && (status == "doing" || status == "review")
            {
                c.execute("UPDATE tickets SET branch=?1 WHERE id=?2", rusqlite::params![b, id])?;
            }
            if let Some(n) = &note {
                crate::add_note_as(c, id, n, &crate::model::now(), "human")?;
            }
            Ok((id, before, before_branch))
        })
        .map_err(|e| (400, e.0))?;
    let reopened = !unfinished(&before) && unfinished(&g.get(id).status);
    let cancelled = g.get(id).status == "cancelled" && before != "cancelled";
    let warning = [
        crate::open_children_warning(&g, id),
        reopened.then(|| crate::reopen_warning(&g, id)).flatten(),
        cancelled.then(|| crate::cancel_warning(&g, id)).flatten(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let warning = (!warning.is_empty()).then(|| warning.join(" "));
    Ok(json!({ "id": id, "name": g.name(id), "status": g.get(id).status, "before": before, "before_branch": before_branch, "warning": warning }))
}

/// POST /api/ticket/<id>/note {body}: a note by the human author.
fn add_note(dir: &Path, raw_id: &str, raw: &[u8]) -> Reply {
    let v = parse(raw)?;
    let body = clean_body(text(&v, "body").unwrap_or_default());
    if body.is_empty() {
        return Err((400, "The note is empty.".into()));
    }
    let mut s = open_store(dir)?;
    let (id, g) = s
        .write(|c, g| {
            let id = g.resolve(raw_id)?;
            crate::add_note_as(c, id, &body, &crate::model::now(), "human")?;
            Ok(id)
        })
        .map_err(|e| (400, e.0))?;
    Ok(json!({ "id": id, "name": g.name(id) }))
}

/// POST /api/ticket/<id>/edit: every field the form shows; "" clears an optional one.
fn edit(dir: &Path, raw_id: &str, raw: &[u8]) -> Reply {
    let v = parse(raw)?;
    let e = crate::TicketEdit {
        title: text(&v, "title"),
        code: text(&v, "code"),
        kind: text(&v, "kind"),
        project: text(&v, "project"),
        milestone: text(&v, "milestone"),
        parent: text(&v, "parent"),
        assignee: text(&v, "assignee"),
        priority: text(&v, "priority"),
        body: text(&v, "body").map(clean_body),
        tags: list(&v, "tags")?,
        blocked_by: list(&v, "blocked_by")?,
    };
    let mut s = open_store(dir)?;
    let (id, g, changed, busy) = crate::edit_ticket(&mut s, raw_id, &e).map_err(|e| (400, e.0))?;
    let brief = e.body.as_deref().and_then(|b| crate::brief_warning(b, &g.name(id)));
    Ok(json!({ "id": id, "name": g.name(id), "changed": changed, "warning": crate::in_progress_warning(&g, &busy).or(brief) }))
}

/// POST /api/views {rev, views}: replace the saved views, if rev is still current.
fn save_views(dir: &Path, raw: &[u8]) -> Reply {
    let v = parse(raw)?;
    let rev = text(&v, "rev").unwrap_or_default();
    let new = crate::views::save(dir, &rev, v.get("views").unwrap_or(&Value::Null))?;
    Ok(json!({ "rev": new }))
}

/// POST /api/tickets: the same checks as `tk add`.
fn add_ticket(dir: &Path, raw: &[u8]) -> Reply {
    let v = parse(raw)?;
    let text = |k: &str| text(&v, k);
    let blocked_by = list(&v, "blocked_by")?.unwrap_or_default();
    let new = crate::NewTicket {
        title: text("title").unwrap_or_default(),
        code: text("code"),
        kind: text("kind"),
        project: text("project"),
        milestone: text("milestone"),
        parent: text("parent"),
        assignee: text("assignee"),
        priority: text("priority"),
        blocked_by,
        tags: list(&v, "tags")?.unwrap_or_default(),
        body: clean_body(text("body").unwrap_or_default()),
    };
    if new.title.trim().is_empty() {
        return Err((400, "Give the ticket a title.".into()));
    }
    let mut s = open_store(dir)?;
    let (id, g) = crate::create_ticket(&mut s, &new).map_err(|e| (400, e.0))?;
    Ok(json!({ "id": id, "name": g.name(id), "warning": crate::brief_warning(&new.body, &g.name(id)) }))
}

fn json_result(r: std::result::Result<Value, (u16, String)>) -> (u16, &'static str, Vec<u8>) {
    match r {
        Ok(v) => (200, "application/json", v.to_string().into_bytes()),
        Err((code, msg)) => (code, "application/json", json!({ "error": msg }).to_string().into_bytes()),
    }
}

fn respond(mut s: TcpStream, status: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    };
    write!(
        s,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'\r\n\
         Connection: close\r\n\r\n",
        body.len()
    )?;
    s.write_all(body)?;
    s.flush()
}

fn open_graph(dir: &Path) -> std::result::Result<(Store, Graph), (u16, String)> {
    let s = Store::open_at(PathBuf::from(dir)).map_err(|e| (500, e.0))?;
    let g = s.graph().map_err(|e| (500, e.0))?;
    Ok((s, g))
}

fn first_line(s: &str, max: usize) -> String {
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if line.chars().count() > max {
        format!("{}…", line.chars().take(max).collect::<String>())
    } else {
        line.to_string()
    }
}

/// Everything the page needs in one response: summary, every ticket without
/// its body and notes, and the latest activity.
/// A short key for this project, so the page can keep per-project settings in the browser
/// even though every project's page shares one address.
fn project_key(dir: &Path) -> String {
    let path = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    crate::store::hash(path.to_string_lossy().as_bytes())[..12].to_string()
}

fn state(dir: &Path) -> std::result::Result<Value, (u16, String)> {
    let (s, g) = open_graph(dir)?;
    let views = crate::views::load(dir);
    let mut counts = json!({ "total": g.t.len(), "open": 0, "doing": 0, "review": 0, "done": 0, "cancelled": 0, "ready": 0, "blocked": 0 });
    let mut tickets = Vec::with_capacity(g.t.len());
    let mut activity: Vec<(String, Value)> = Vec::new();
    for (id, t) in &g.t {
        let ready = g.is_ready(*id);
        let blocked = g.is_blocked(*id);
        counts[t.status.as_str()] = json!(counts[t.status.as_str()].as_u64().unwrap_or(0) + 1);
        if ready {
            counts["ready"] = json!(counts["ready"].as_u64().unwrap_or(0) + 1);
        }
        if blocked {
            counts["blocked"] = json!(counts["blocked"].as_u64().unwrap_or(0) + 1);
        }
        let blocked_by: Vec<i64> = if unfinished(&t.status) { g.active_blockers(*id) } else { Vec::new() };
        tickets.push(json!({
            "id": id, "num": g.num(*id), "name": g.name(*id), "code": t.code, "title": t.title,
            "status": t.status, "kind": t.kind, "project": t.project, "milestone": t.milestone, "assignee": t.assignee, "tags": t.tags, "branch": t.branch,
            "priority": t.priority.as_deref().unwrap_or("normal"),
            "parent_id": t.parent_id, "ready": ready, "blocked": blocked, "blocked_by": blocked_by,
            "open_children": g.open_children(*id), "children": g.children_of(*id),
            "created_at": t.created_at, "updated_at": t.updated_at, "closed_at": t.closed_at,
            "notes": t.notes.len(), "last_note_at": t.notes.last().map(|n| n.created_at.clone()),
        }));
        activity.push((t.created_at.clone(), json!({ "at": t.created_at, "type": "created", "ticket": id, "text": t.title })));
        if let Some(c) = &t.closed_at {
            activity.push((c.clone(), json!({ "at": c, "type": t.status, "ticket": id, "text": t.title })));
        }
        for n in &t.notes {
            activity.push((
                n.created_at.clone(),
                json!({ "at": n.created_at, "type": "note", "ticket": id, "author": n.author, "text": first_line(&n.body, 160) }),
            ));
        }
    }
    let mut next = g.ready();
    g.next_order(&mut next);
    let agent_next: Vec<i64> = next.iter().copied().filter(|i| g.get(*i).assignee.is_none()).collect();
    let tied = g.tied_with_first(&agent_next);
    let why: serde_json::Map<String, Value> = next.iter().map(|i| (i.to_string(), json!(g.reasons(*i)))).collect();
    activity.sort_by(|a, b| b.0.cmp(&a.0));
    activity.truncate(60);
    Ok(json!({
        "project": project_name(dir),
        "version": env!("CARGO_PKG_VERSION"),
        "generated_at": crate::model::now(),
        "problems": s.problems().unwrap_or_default(),
        "views": views.views,
        "views_rev": views.rev,
        "views_error": views.error,
        "project_key": project_key(dir),
        "counts": counts,
        "tickets": tickets,
        "next_order": next,
        "next": { "first": agent_next.first(), "tied": if tied.len() > 1 { tied } else { Vec::new() } },
        "why": why,
        "activity": activity.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
    }))
}

fn ticket(dir: &Path, raw: &str) -> std::result::Result<Value, (u16, String)> {
    let (_s, g) = open_graph(dir)?;
    let id = g.resolve(raw).map_err(|e| (404, e.0))?;
    let mut v = render::ticket_json(&g, id, true);
    v["num"] = json!(g.num(id));
    v["name"] = json!(g.name(id));
    v["blocks"] = json!(g.blocked_by_this(id));
    v["blockers"] = json!(g.blockers_of(id));
    v["related"] = json!(g.related_to(id));
    Ok(v)
}
