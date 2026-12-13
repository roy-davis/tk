//! Personal views for the `tk serve` page: `.tk/views.json`, git-ignored, never committed.
//!
//! A view is a name plus the page's filters and grouping. The page saves the whole list at
//! once, naming the revision it started from, so a second tab cannot overwrite a newer save.

use crate::store;
use serde_json::{json, Map, Value};
use std::path::Path;

pub const FILE: &str = "views.json";
const LANES: [&str; 7] = ["doing", "review", "ready", "blocked", "open", "done", "cancelled"];
const GROUPS: [&str; 3] = ["status", "milestone", "tag"];
const FIELDS: [&str; 5] = ["milestone", "kind", "assignee", "tag", "q"];
/// The page's built-in view, which is never saved.
const BUILT_IN: &str = "All tickets";

pub struct Loaded {
    /// The saved views, in sidebar order: a JSON array.
    pub views: Value,
    /// A hash of the file's bytes; "" when there is no file.
    pub rev: String,
    /// Why the file could not be read, when it could not.
    pub error: Option<String>,
}

pub fn load(dir: &Path) -> Loaded {
    let bytes = match std::fs::read(dir.join(FILE)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded { views: json!([]), rev: String::new(), error: None },
        Err(e) => return Loaded { views: json!([]), rev: String::new(), error: Some(unreadable(&e.to_string())) },
    };
    let rev = store::hash(&bytes);
    let mut version = 1;
    let parsed: Result<Value, String> = serde_json::from_slice::<Value>(&bytes)
        .map_err(|e| e.to_string())
        .and_then(|v| {
            version = v.get("version").and_then(Value::as_i64).unwrap_or(1);
            v.get("views").cloned().ok_or_else(|| "no \"views\" list".to_string())
        })
        .and_then(|v| validate(&v))
        .map(|v| if version < 2 { with_review(v) } else { v });
    match parsed {
        Ok(views) => Loaded { views, rev, error: None },
        Err(e) => Loaded { views: json!([]), rev, error: Some(unreadable(&e)) },
    }
}

/// Views saved before In review existed: wherever a view shows In progress it now also shows
/// In review, which used to be part of In progress. The file itself is left alone.
fn with_review(mut views: Value) -> Value {
    for v in views.as_array_mut().into_iter().flatten() {
        if let Some(list) = v.get_mut("statuses").and_then(Value::as_array_mut)
            && let Some(at) = list.iter().position(|s| s == "doing")
            && !list.iter().any(|s| s == "review")
        {
            list.insert(at + 1, json!("review"));
        }
    }
    views
}

fn unreadable(why: &str) -> String {
    format!(".tk/views.json could not be read ({why}). Fix or delete it; views are not saved until then.")
}

/// Replace the saved list, if `rev` is still the file's revision. Returns the new revision.
pub fn save(dir: &Path, rev: &str, views: &Value) -> Result<String, (u16, String)> {
    let views = validate(views).map_err(|e| (400, e))?;
    let cur = load(dir);
    if cur.error.is_some() {
        return Err((409, cur.error.unwrap_or_default()));
    }
    if cur.rev != rev {
        return Err((409, "Views were changed in another tab. The list has been reloaded; make your change again.".into()));
    }
    let text = serde_json::to_string_pretty(&json!({ "version": 2, "views": views })).map_err(|e| (500, e.to_string()))? + "\n";
    if let Some(root) = dir.parent() {
        crate::ensure_line(&root.join(".gitignore"), ".tk/views.json").map_err(|e| (500, e.0))?;
    }
    store::write_atomic(&dir.join(FILE), &text).map_err(|e| (500, e.0))?;
    Ok(store::hash(text.as_bytes()))
}

/// Check a list of views and keep only the known keys, with defaults filled in.
fn validate(v: &Value) -> Result<Value, String> {
    let list = v.as_array().ok_or("Views must be a list.")?;
    let mut names: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for item in list {
        let o = item.as_object().ok_or("Each view must be an object.")?;
        let name = o.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if name.is_empty() {
            return Err("Give the view a name.".into());
        }
        if name.eq_ignore_ascii_case(BUILT_IN) {
            return Err(format!("\"{BUILT_IN}\" is built in. Pick another name."));
        }
        if names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            return Err(format!("There is already a view named \"{name}\". Pick another name."));
        }
        names.push(name.clone());
        let group = o.get("group").and_then(Value::as_str).unwrap_or("status");
        if !GROUPS.contains(&group) {
            return Err(format!("Unknown grouping \"{group}\". Use status, milestone or tag."));
        }
        let mut statuses = Vec::new();
        for s in o.get("statuses").and_then(Value::as_array).cloned().unwrap_or_default() {
            let s = s.as_str().unwrap_or("");
            if !LANES.contains(&s) {
                return Err(format!("Unknown status \"{s}\". Use {}.", LANES.join(", ")));
            }
            statuses.push(s.to_string());
        }
        let mut m = Map::new();
        m.insert("name".into(), json!(name));
        m.insert("statuses".into(), json!(statuses));
        m.insert("group".into(), json!(group));
        for f in FIELDS {
            m.insert(f.into(), json!(o.get(f).and_then(Value::as_str).unwrap_or("")));
        }
        out.push(Value::Object(m));
    }
    Ok(Value::Array(out))
}
