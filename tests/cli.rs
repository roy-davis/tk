//! End-to-end tests: each runs the real binary in a temporary project.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Env {
    dir: PathBuf,
}

struct Out {
    code: i32,
    out: String,
    err: String,
}

impl Env {
    fn new() -> Env {
        let dir = std::env::temp_dir().join(format!("tk-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let e = Env { dir };
        e.ok(&["init"]);
        e
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_tk"));
        c.args(args).current_dir(&self.dir).env("HOME", self.dir.join("home")).env_remove("TK_AUTHOR").env("NO_COLOR", "1");
        c
    }

    fn run_in(&self, cwd: &Path, args: &[&str], stdin: Option<&str>, env: &[(&str, &str)]) -> Out {
        let mut c = self.cmd(args);
        c.current_dir(cwd);
        for (k, v) in env {
            c.env(k, v);
        }
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        {
            let mut si = child.stdin.take().unwrap();
            if let Some(s) = stdin {
                si.write_all(s.as_bytes()).unwrap();
            }
        }
        let o: Output = child.wait_with_output().unwrap();
        Out {
            code: o.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&o.stdout).into(),
            err: String::from_utf8_lossy(&o.stderr).into(),
        }
    }

    fn run(&self, args: &[&str]) -> Out {
        self.run_in(&self.dir, args, None, &[])
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert_eq!(o.code, 0, "tk {args:?} failed: {}{}", o.out, o.err);
        o.out
    }

    fn fails(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert_eq!(o.code, 1, "tk {args:?} should fail: {}{}", o.out, o.err);
        o.err
    }

    fn jsonl(&self) -> String {
        std::fs::read_to_string(self.dir.join(".tk/tickets.jsonl")).unwrap()
    }

    fn git(&self, args: &[&str]) {
        let o = Command::new("git")
            .args(args)
            .current_dir(&self.dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    /// A dependency chain: A1 blocks B1; B1 blocks B2, B3, B4, B5.
    fn chain(&self) {
        self.ok(&["add", "Animal register", "--code", "A1", "--kind", "slice"]);
        self.ok(&["add", "Daily feed log", "--code", "B1", "--blocked-by", "A1"]);
        for s in ["B2", "B3", "B4", "B5"] {
            self.ok(&["add", &format!("{s} feed report"), "--code", s, "--blocked-by", "B1"]);
        }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn codes(list: &str) -> Vec<String> {
    list.lines().filter(|l| l.starts_with('#')).map(|l| l.split_whitespace().nth(1).unwrap().to_string()).collect()
}

#[test]
fn init_creates_files_and_connects_claude_code() {
    let e = Env::new();
    assert!(e.dir.join(".tk/tickets.jsonl").exists());
    assert!(e.dir.join(".tk/config.json").exists());
    let gi = std::fs::read_to_string(e.dir.join(".gitignore")).unwrap();
    assert!(gi.contains(".tk/tk.db*"));
    let md = std::fs::read_to_string(e.dir.join("CLAUDE.md")).unwrap();
    assert_eq!(md, "## Tickets\nWork is tracked with tk. Use the tk skill before picking, creating or closing tickets.\n");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.dir.join(".claude/settings.json")).unwrap()).unwrap();
    assert_eq!(v["permissions"]["allow"][0], "Bash(tk:*)");
    assert_eq!(v["env"]["TK_AUTHOR"], "agent");
    assert_eq!(v["hooks"]["SessionStart"][0]["hooks"][0]["command"], "tk context");
    // Running again changes nothing.
    let settings = std::fs::read_to_string(e.dir.join(".claude/settings.json")).unwrap();
    let out = e.ok(&["init"]);
    assert!(out.contains("already points") && out.contains("already has"), "{out}");
    assert_eq!(std::fs::read_to_string(e.dir.join(".gitignore")).unwrap(), gi);
    assert_eq!(std::fs::read_to_string(e.dir.join("CLAUDE.md")).unwrap(), md);
    assert_eq!(std::fs::read_to_string(e.dir.join(".claude/settings.json")).unwrap(), settings);
}

#[test]
fn init_merges_into_existing_claude_files() {
    let e = Env::new();
    let dir = e.dir.join("other");
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(dir.join("CLAUDE.md"), "# Project\nKeep this.").unwrap();
    std::fs::write(
        dir.join(".claude/settings.json"),
        r#"{"model":"opus","permissions":{"allow":["Bash(npm test)"],"deny":["Read(.env)"]},"env":{"FOO":"1"},"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo hi"}]}],"Stop":[]}}"#,
    )
    .unwrap();
    let o = e.run_in(&dir, &["init"], None, &[]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.out.contains("Updated .claude/settings.json"), "{}", o.out);
    let md = std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
    assert!(md.starts_with("# Project\nKeep this.\n\n## Tickets\n"), "{md}");
    let text = std::fs::read_to_string(dir.join(".claude/settings.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["model"], "opus");
    assert_eq!(v["permissions"]["allow"], serde_json::json!(["Bash(npm test)", "Bash(tk:*)"]));
    assert_eq!(v["permissions"]["deny"][0], "Read(.env)");
    assert_eq!(v["env"]["FOO"], "1");
    assert_eq!(v["env"]["TK_AUTHOR"], "agent");
    assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
    assert!(v["hooks"]["Stop"].is_array());
    // Key order is kept: "model" still comes first.
    assert!(text.trim_start().starts_with("{\n  \"model\""), "{text}");
    // A second run adds nothing.
    e.run_in(&dir, &["init"], None, &[]);
    assert_eq!(std::fs::read_to_string(dir.join(".claude/settings.json")).unwrap(), text);
}

#[test]
fn init_leaves_unparseable_settings_alone() {
    let e = Env::new();
    let dir = e.dir.join("jsonc");
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    let odd = "{ // comment\n \"model\": \"opus\" }\n";
    std::fs::write(dir.join(".claude/settings.json"), odd).unwrap();
    let o = e.run_in(&dir, &["init"], None, &[]);
    assert_eq!(o.code, 0);
    assert!(o.err.contains("left .claude/settings.json unchanged") && o.err.contains("Bash(tk:*)"), "{}", o.err);
    assert_eq!(std::fs::read_to_string(dir.join(".claude/settings.json")).unwrap(), odd);
}

#[test]
fn init_no_claude_only_prints() {
    let e = Env::new();
    let dir = e.dir.join("quiet");
    std::fs::create_dir_all(&dir).unwrap();
    let o = e.run_in(&dir, &["init", "--no-claude"], None, &[]);
    assert!(o.out.contains("Bash(tk:*)") && o.out.contains("Use the tk skill"));
    assert!(!dir.join("CLAUDE.md").exists() && !dir.join(".claude").exists());
}

#[test]
fn ready_follows_the_dependency_chain() {
    let e = Env::new();
    e.chain();
    assert_eq!(codes(&e.ok(&["ready"])), ["A1"]);
    e.ok(&["done", "A1"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["B1"]);
    e.ok(&["done", "B1"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["B2", "B3", "B4", "B5"]);
}

#[test]
fn one_line_format() {
    let e = Env::new();
    e.chain();
    let l = e.ok(&["list"]);
    assert!(l.contains("#2  B1  open  Daily feed log  [blocked by A1]"), "{l}");
    // Code column omitted when no ticket in the list has a code.
    let e2 = Env::new();
    e2.ok(&["add", "Plain"]);
    assert_eq!(e2.ok(&["list"]).trim(), "#1  open  Plain");
}

#[test]
fn parent_with_open_children_is_a_container() {
    let e = Env::new();
    e.ok(&["add", "Parent", "--code", "P"]);
    e.ok(&["add", "Child one", "--code", "C1", "--parent", "P"]);
    e.ok(&["add", "Child two", "--code", "C2", "--parent", "P", "--blocked-by", "C1"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["C1"]);
    e.ok(&["done", "C1"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["C2"]);
    e.ok(&["done", "C2"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["P"]);
    let tree = e.ok(&["tree", "P"]);
    assert!(tree.contains("\n  #2"), "{tree}");
}

#[test]
fn sub_tickets_of_a_blocked_parent_are_blocked() {
    let e = Env::new();
    e.ok(&["add", "Gate", "--code", "G"]);
    e.ok(&["add", "Parent", "--code", "P", "--blocked-by", "G"]);
    e.ok(&["add", "Child", "--code", "C", "--parent", "P"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["G"]);
    let err = e.fails(&["start", "C"]);
    assert!(err.contains("blocked by G"), "{err}");
}

#[test]
fn block_refuses_cycles_and_names_them() {
    let e = Env::new();
    e.chain();
    let err = e.fails(&["block", "B5", "A1"]);
    assert!(err.contains("B5 → A1 → B1 → B5"), "{err}");
    let err = e.fails(&["block", "A1", "A1"]);
    assert!(err.contains("itself"));
    // Parent cycles too.
    e.ok(&["edit", "B1", "--parent", "A1"]);
    let err = e.fails(&["edit", "A1", "--parent", "B1"]);
    assert!(err.contains("Refused"), "{err}");
}

#[test]
fn start_refuses_blocked_with_a_hint() {
    let e = Env::new();
    e.chain();
    let err = e.fails(&["start", "B1"]);
    assert_eq!(err.trim(), "B1 is blocked by A1 (open). Run tk show A1, or tk unblock A1 B1 if the dependency is wrong.");
    e.ok(&["unblock", "A1", "B1"]);
    assert!(e.ok(&["start", "B1"]).contains("doing"));
    let err = e.fails(&["unblock", "A1", "B1"]);
    assert!(err.contains("does not block"));
}

#[test]
fn unknown_ids_name_the_next_command() {
    let e = Env::new();
    assert_eq!(e.fails(&["show", "Z9"]).trim(), "No ticket Z9. Run tk list --all to see codes.");
    assert!(e.fails(&["show", "99"]).contains("tk list --all"));
    assert!(!e.fails(&["bogus"]).is_empty());
}

#[test]
fn ids_codes_and_hash_numbers_all_resolve() {
    let e = Env::new();
    e.ok(&["add", "One", "--code", "B1"]);
    for id in ["1", "#1", "B1", "b1"] {
        assert!(e.ok(&["show", id]).starts_with("#1  B1  One"));
    }
    assert!(e.fails(&["add", "Dup", "--code", "B1"]).contains("already used"));
    assert!(e.fails(&["add", "Num", "--code", "12"]).contains("must not be a number"));
}

#[test]
fn bodies_and_notes_from_stdin() {
    let e = Env::new();
    let o = e.run_in(&e.dir, &["add", "Brief", "--body", "-"], Some("Job: x\nDone when: y\nContext budget: z\n"), &[]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.err.is_empty(), "no warning expected: {}", o.err);
    let o = e.run_in(&e.dir, &["note", "1", "-"], Some("multi\nline"), &[]);
    assert_eq!(o.code, 0);
    let o = e.run_in(&e.dir, &["done", "1", "--note", "-"], Some("Branch: b\nTests: ok"), &[]);
    assert_eq!(o.code, 0);
    let show = e.ok(&["show", "1"]);
    assert!(show.contains("Done when: y"));
    assert!(show.contains("multi\nline"));
    assert!(show.contains("Branch: b"));
    assert!(show.contains("status: done"));
}

#[test]
fn add_warns_without_done_when_or_budget() {
    let e = Env::new();
    let o = e.run(&["add", "Thin"]);
    assert_eq!(o.code, 0);
    assert!(o.err.contains("Done when or Context budget"), "{}", o.err);
    let o = e.run(&["add", "Half", "--body", "Done when: x"]);
    assert!(o.err.contains("no Context budget line"), "{}", o.err);
    assert_eq!(e.ok(&["list"]).lines().count(), 2);
}

#[test]
fn edit_changes_only_given_fields_and_clears_with_empty() {
    let e = Env::new();
    e.ok(&["add", "Title", "--code", "A", "--kind", "slice", "--project", "p", "--milestone", "M1", "--body", "b"]);
    e.ok(&["edit", "A", "--title", "New title", "--kind", ""]);
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "A", "--json"])).unwrap();
    assert_eq!(j["title"], "New title");
    assert_eq!(j["kind"], serde_json::Value::Null);
    assert_eq!(j["project"], "p");
    assert_eq!(j["milestone"], "M1");
    assert_eq!(j["body"], "b");
    assert!(e.fails(&["edit", "A"]).contains("Nothing to change"));
}

#[test]
fn status_commands() {
    let e = Env::new();
    e.ok(&["add", "T", "--code", "T"]);
    assert!(e.ok(&["start", "T"]).contains("doing"));
    assert!(e.ok(&["cancel", "T", "--note", "not needed"]).contains("cancelled"));
    assert!(e.fails(&["start", "T"]).contains("tk reopen T"));
    assert!(e.ok(&["reopen", "T"]).contains("open"));
    assert!(e.ok(&["list", "--status", "open"]).contains("#1"));
    assert!(e.ok(&["list", "--status", "done"]).contains("No tickets match"));
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "T", "--json"])).unwrap();
    assert_eq!(j["closed_at"], serde_json::Value::Null);
}

#[test]
fn list_filters_all_and_cap() {
    let e = Env::new();
    for i in 0..25 {
        let m = if i % 2 == 0 { "M1" } else { "M2" };
        e.ok(&["add", &format!("T{i}"), "--milestone", m]);
    }
    e.ok(&["done", "1"]);
    let l = e.ok(&["list"]);
    assert_eq!(l.lines().count(), 21);
    assert!(l.ends_with("… 4 more. Narrow with --project, --milestone or --kind, or pass --limit 0.\n"), "{l}");
    assert_eq!(e.ok(&["list", "--limit", "0"]).lines().count(), 24);
    assert_eq!(e.ok(&["list", "--all", "--limit", "0"]).lines().count(), 25);
    assert_eq!(e.ok(&["list", "--milestone", "M2"]).lines().count(), 12);
    assert_eq!(e.ok(&["ready", "--milestone", "M1", "--limit", "0"]).lines().count(), 12);
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["list", "--json", "--limit", "0"])).unwrap();
    assert_eq!(j.as_array().unwrap().len(), 24);
    assert!(j[0].get("title").is_some() && j[0].get("status").is_some() && j[0].get("parent_id").is_some());
}

#[test]
fn show_limits_notes_to_five() {
    let e = Env::new();
    e.ok(&["add", "T"]);
    for i in 1..=7 {
        e.ok(&["note", "1", &format!("note number {i}")]);
    }
    let s = e.ok(&["show", "1"]);
    assert!(s.contains("2 earlier not shown; tk show #1 --notes all"), "{s}");
    assert!(!s.contains("note number 2\n") && s.contains("note number 7"));
    assert!(e.ok(&["show", "1", "--notes", "all"]).contains("note number 1"));
}

#[test]
fn search_finds_title_body_and_notes() {
    let e = Env::new();
    e.ok(&["add", "Alpha", "--body", "mentions the hay barn"]);
    e.ok(&["add", "Beta"]);
    e.ok(&["note", "2", "Found a Hay Barn bug"]);
    e.ok(&["add", "Gamma"]);
    assert_eq!(e.ok(&["search", "hay barn"]).lines().count(), 2);
    assert!(e.ok(&["search", "gam"]).contains("Gamma"));
}

#[test]
fn relate_and_show_sections() {
    let e = Env::new();
    e.chain();
    e.ok(&["relate", "B1", "B2"]);
    e.ok(&["relate", "B2", "B1"]); // no duplicate
    let s = e.ok(&["show", "B1"]);
    assert!(s.contains("Blocked by:\n  #1  A1  open  Animal register"), "{s}");
    assert!(s.contains("Blocks:"));
    assert_eq!(s.matches("Related:").count(), 1);
    assert_eq!(e.jsonl().matches("relates").count(), 1);
}

#[test]
fn next_shows_the_first_ready_ticket_in_full() {
    let e = Env::new();
    e.chain();
    let n = e.ok(&["next"]);
    assert!(n.starts_with("#1  A1  Animal register\nstatus: open (ready)"), "{n}");
    assert!(n.contains("Blocks:"));
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["next", "--json"])).unwrap();
    assert_eq!(j["code"], "A1");
}

#[test]
fn notes_record_the_author() {
    let e = Env::new();
    e.ok(&["add", "T"]);
    e.run_in(&e.dir, &["note", "1", "from agent"], None, &[("TK_AUTHOR", "agent")]);
    e.ok(&["note", "1", "from human"]);
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "1", "--json"])).unwrap();
    assert_eq!(j["notes"][0]["author"], "agent");
    assert_eq!(j["notes"][1]["author"], "human");
}

#[test]
fn jsonl_is_sorted_one_line_per_ticket_and_round_trips() {
    let e = Env::new();
    e.chain();
    e.ok(&["note", "B1", "hello"]);
    let before = e.jsonl();
    assert!(before.ends_with('\n'));
    assert_eq!(before.lines().count(), 6);
    for (i, l) in before.lines().enumerate() {
        let v: serde_json::Value = serde_json::from_str(l).unwrap();
        assert_eq!(v["id"], i as i64 + 1);
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
    }
    // Delete the cache; rebuild; the next write produces identical text.
    for f in ["tk.db", "tk.db-wal", "tk.db-shm"] {
        let _ = std::fs::remove_file(e.dir.join(".tk").join(f));
    }
    e.ok(&["rebuild"]);
    e.ok(&["note", "B1", "again"]);
    let after = e.jsonl();
    let strip = |s: &str| s.lines().filter(|l| !l.contains("\"B1\"")).map(String::from).collect::<Vec<_>>();
    assert_eq!(strip(&before), strip(&after));
}

#[test]
fn external_edit_is_picked_up_without_rebuild() {
    let e = Env::new();
    e.ok(&["add", "Original"]);
    let text = e.jsonl().replace("Original", "Edited by hand");
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), text).unwrap();
    assert!(e.ok(&["list"]).contains("Edited by hand"));
    // Works from a subfolder too.
    std::fs::create_dir_all(e.dir.join("src/deep")).unwrap();
    let o = e.run_in(&e.dir.join("src/deep"), &["list"], None, &[]);
    assert!(o.out.contains("Edited by hand"));
}

#[test]
fn invalid_jsonl_names_the_line() {
    let e = Env::new();
    e.ok(&["add", "One"]);
    let mut t = e.jsonl();
    t.push_str("<<<<<<< HEAD\n");
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), t).unwrap();
    assert!(e.fails(&["list"]).contains("line 2 is not a valid ticket"));
}

#[test]
fn git_merge_is_clean_and_check_fix_renumbers() {
    let e = Env::new();
    e.git(&["init", "-q", "-b", "main"]);
    e.ok(&["add", "Base", "--code", "B"]);
    e.git(&["add", "-A"]);
    e.git(&["commit", "-qm", "base"]);
    let pause = || std::thread::sleep(std::time::Duration::from_millis(5));
    // Branch "other" creates #2 first, and B blocks it.
    e.git(&["checkout", "-qb", "other"]);
    e.ok(&["add", "From other branch"]);
    e.ok(&["block", "B", "2"]);
    e.git(&["commit", "-qam", "other"]);
    // Main creates its own #2 later, B blocks that one too, and B gets a note.
    e.git(&["checkout", "-q", "main"]);
    pause();
    e.ok(&["add", "From main"]);
    pause();
    e.ok(&["block", "B", "2"]);
    e.ok(&["note", "B", "main note"]);
    e.git(&["commit", "-qam", "main"]);
    e.git(&["merge", "-q", "--no-edit", "other"]); // clean thanks to merge=union

    let o = e.run(&["list"]);
    assert!(o.err.contains("duplicate ids #1, #2"), "{}", o.err);
    assert!(e.fails(&["add", "Blocked write"]).contains("tk check --fix"));
    assert!(e.fails(&["check"]).contains("problems"));
    let fix = e.ok(&["check", "--fix"]);
    assert!(fix.contains("Merged 2 copies of #1"), "{fix}");
    assert!(fix.contains("Renumbered #2 \"From main\" (created later) to #3"), "{fix}");
    let l = e.ok(&["list"]);
    assert!(l.contains("#2     open  From other branch") && l.contains("#3     open  From main"), "{l}");
    let b = e.ok(&["show", "B"]);
    assert!(b.contains("main note"), "{b}");
    // Each branch's block points at that branch's ticket.
    assert!(b.contains("Blocks:\n  #2  open  From other branch  [blocked by B]\n  #3  open  From main  [blocked by B]"), "{b}");
    assert!(e.ok(&["check"]).contains("No problems"));
    e.ok(&["add", "Writes work again"]);
}

#[test]
fn check_reports_broken_references_and_cycles() {
    let e = Env::new();
    e.ok(&["add", "A", "--code", "A"]);
    e.ok(&["add", "B", "--code", "B", "--blocked-by", "A"]);
    let t = e.jsonl().replace("\"relations\":[]", "\"relations\":[{\"created_at\":null,\"to\":1,\"type\":\"blocks\"},{\"created_at\":null,\"to\":9,\"type\":\"blocks\"}]");
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), t).unwrap();
    let o = e.run(&["check"]);
    assert_eq!(o.code, 1);
    assert!(o.out.contains("#2 blocks #9, which does not exist"), "{}", o.out);
    assert!(o.out.contains("Blocking cycle"), "{}", o.out);
    let o = e.run(&["check", "--fix"]);
    assert!(o.out.contains("Removed #2 blocks #9"));
    assert_eq!(o.code, 1, "cycle still needs a person");
}

#[test]
fn concurrent_notes_all_succeed() {
    let e = Env::new();
    e.ok(&["add", "Shared"]);
    let children: Vec<_> = (0..12)
        .map(|i| {
            let mut c = e.cmd(&["note", "1", &format!("parallel {i}")]);
            c.stdout(Stdio::null()).stderr(Stdio::piped());
            c.spawn().unwrap()
        })
        .collect();
    for ch in children {
        let o = ch.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "1", "--json"])).unwrap();
    assert_eq!(j["notes"].as_array().unwrap().len(), 12);
    assert_eq!(e.jsonl().matches("parallel").count(), 12);
}

#[test]
fn context_is_capped_and_silent_outside_a_project() {
    let e = Env::new();
    e.chain();
    e.ok(&["start", "A1"]);
    let c = e.ok(&["context"]);
    assert!(c.contains("In progress:\n#1  A1"), "{c}");
    assert!(c.contains("not installed"));
    let conv: String = (0..60).map(|i| format!("rule {i}\n")).collect();
    std::fs::write(e.dir.join(".tk/conventions.md"), conv).unwrap();
    let c = e.ok(&["context"]);
    assert_eq!(c.lines().count(), 40);
    assert!(c.trim_end().ends_with("Run tk context --full to see the rest."));
    assert!(e.ok(&["context", "--full"]).contains("rule 59"));
    let outside = std::env::temp_dir().join(format!("tk-outside-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    let o = e.run_in(&outside, &["context"], None, &[]);
    assert_eq!((o.code, o.out.as_str()), (0, ""));
    let o = e.run_in(&outside, &["list"], None, &[]);
    assert!(o.code == 1 && o.err.contains("tk init"));
}

#[test]
fn skill_install_and_version_warning() {
    let e = Env::new();
    let out = e.ok(&["skill", "install"]);
    assert!(out.contains("5 files"));
    let skill = e.dir.join("home/.claude/skills/tk/SKILL.md");
    let text = std::fs::read_to_string(&skill).unwrap();
    assert!(text.starts_with("---\nname: tk\ndescription:"));
    assert!(text.contains(&format!("tk-version: {}", env!("CARGO_PKG_VERSION"))));
    assert!(text.lines().count() <= 150);
    for f in ["planning.md", "briefs.md", "reports.md", "recovery.md"] {
        let t = std::fs::read_to_string(e.dir.join("home/.claude/skills/tk").join(f)).unwrap();
        assert!(t.lines().count() <= 200, "{f}");
    }
    assert!(!e.ok(&["context"]).contains("skill install"), "no warning when current");
    std::fs::write(&skill, text.replace(&format!("tk-version: {}", env!("CARGO_PKG_VERSION")), "tk-version: 0.0.1")).unwrap();
    assert!(e.ok(&["context"]).contains("from tk 0.0.1"));
    e.ok(&["skill", "install", "--project"]);
    assert!(e.dir.join(".claude/skills/tk/SKILL.md").exists());
    assert!(e.dir.join(".claude/agents/tk-planner.md").exists());
}

#[test]
fn planner_agent_installs_and_respects_own_copies() {
    let e = Env::new();
    e.ok(&["skill", "install"]);
    let agent = e.dir.join("home/.claude/agents/tk-planner.md");
    let text = std::fs::read_to_string(&agent).unwrap();
    assert!(text.starts_with("---\nname: tk-planner\ndescription:"));
    assert!(text.contains(&format!("tk-version: {}", env!("CARGO_PKG_VERSION"))));
    assert!(!text.contains("{{TK_VERSION}}"));
    assert!(text.contains(".tk/planning.md"));
    // An old tk-installed copy is replaced.
    std::fs::write(&agent, text.replace(env!("CARGO_PKG_VERSION"), "0.0.1")).unwrap();
    e.ok(&["skill", "install"]);
    assert!(std::fs::read_to_string(&agent).unwrap().contains(env!("CARGO_PKG_VERSION")));
    // A copy without the version line is the user's own and is kept.
    std::fs::write(&agent, "---\nname: tk-planner\n---\nmine\n").unwrap();
    assert!(e.ok(&["skill", "install"]).contains("your own copy"));
    assert_eq!(std::fs::read_to_string(&agent).unwrap(), "---\nname: tk-planner\n---\nmine\n");
}

#[test]
fn template_prints_the_brief_and_planning_skeleton() {
    let e = Env::new();
    let t = e.ok(&["template"]);
    assert!(t.contains("Done when:") && t.contains("Context budget:") && t.contains("Source:"));
    assert_eq!(e.ok(&["template", "brief"]), t);
    let p = e.ok(&["template", "planning"]);
    assert_eq!(p.matches("\n## ").count(), 8, "{p}");
    for h in ["Where the knowledge is", "What counts as delivered", "Order of authority", "## Output"] {
        assert!(p.contains(h));
    }
    assert_eq!(e.run(&["template", "nope"]).code, 1);
}

#[test]
fn every_command_is_fast_with_2000_tickets() {
    let e = Env::new();
    let mut text = String::new();
    for i in 1..=2000 {
        let rel = if i > 1 && i % 3 == 0 { format!("{{\"created_at\":null,\"to\":{},\"type\":\"blocks\"}}", i + 1) } else { String::new() };
        text.push_str(&format!(
            "{{\"body\":\"Done when: x\\nContext budget: y {i}\",\"closed_at\":null,\"code\":\"C{i}\",\"created_at\":\"2026-01-01T00:00:00.000Z\",\"id\":{i},\"kind\":\"slice\",\"milestone\":\"M{}\",\"notes\":[{{\"author\":\"agent\",\"body\":\"n\",\"created_at\":\"2026-01-01T00:00:00.000Z\",\"id\":1}}],\"parent_id\":null,\"project\":\"p\",\"relations\":[{rel}],\"status\":\"open\",\"title\":\"Ticket {i}\",\"updated_at\":\"2026-01-01T00:00:00.000Z\"}}\n",
            i % 10
        ));
    }
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), text).unwrap();
    e.ok(&["list"]); // first run rebuilds the cache
    let budget = if cfg!(debug_assertions) { 1500 } else { 200 };
    for args in [
        vec!["list"], vec!["ready"], vec!["next"], vec!["context"], vec!["show", "C1500"], vec!["search", "Ticket 19"],
        vec!["tree"], vec!["note", "C7", "timing"], vec!["start", "C1"], vec!["block", "C10", "C20"], vec!["check"],
    ] {
        let t = std::time::Instant::now();
        e.ok(&args);
        let ms = t.elapsed().as_millis();
        assert!(ms < budget, "tk {args:?} took {ms} ms");
    }
}
