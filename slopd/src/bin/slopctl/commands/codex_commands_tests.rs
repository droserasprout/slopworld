//! The process lists are those of Codex 0.180 at a Stop: a command, an MCP server, the
//! code-mode host, Codex's own `git` and two hooks, one of them this one.
use super::*;

const CODEX: u32 = 10;
const HOOK: u32 = 90;

struct Proc(tempfile::TempDir);

impl Proc {
    fn new() -> Self {
        let list = Self(tempfile::tempdir().unwrap());
        list.add(1, 0, "tmux: server) (x", &["tmux"], &[]);
        list.add(CODEX, 1, "codex", &["codex", "--no-daemon"], &[]);
        list.add(20, CODEX, "python3", &["python3", "mcp.py"], &["LANG=C"]);
        let host = "codex-code-mode";
        list.add(
            21,
            CODEX,
            host,
            &["codex-code-mode-host"],
            &["CODEX_HOME=/c"],
        );
        list.add(22, CODEX, "git", &["git", "fetch"], &["CODEX_HOME=/c"]);
        list.add(
            91,
            CODEX,
            "sh",
            &["/bin/sh", "other-hook"],
            &["CODEX_HOME=/c"],
        );
        list.add(
            HOOK,
            CODEX,
            "slopctl",
            &["slopctl", "worker-hook"],
            &["CODEX_HOME=/c"],
        );
        list
    }

    fn add(&self, pid: u32, parent: u32, name: &str, args: &[&str], environ: &[&str]) {
        let dir = self.0.path().join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let session = format!("{pid} ({name}) S {parent} {pid} {pid} 0 -1");
        fs::write(dir.join("stat"), session).unwrap();
        fs::write(dir.join("cmdline"), args.join("\0") + "\0").unwrap();
        fs::write(dir.join("environ"), environ.join("\0") + "\0").unwrap();
    }

    fn list(&self) -> Option<Vec<String>> {
        list(self.0.path(), HOOK, "")
    }
}

#[test]
fn only_commands_count_among_the_children_of_codex() {
    let list = Proc::new();
    assert_eq!(list.list(), Some(vec![]));
    let environ = ["CODEX_HOME=/c", "CODEX_TOOL_CALL_ID=c1"];
    let sleep = ["/bin/zsh", "-lc", "sleep 75;\n  echo done"];
    list.add(30, CODEX, "zsh", &sleep, &environ);
    list.add(31, 30, "sleep", &["sleep", "75"], &environ);
    list.add(9, CODEX, "npm run dev", &["npm", "run", "dev"], &environ);
    // Detached from Codex: it is no longer waited for.
    list.add(32, 1, "server", &["server"], &environ);
    assert_eq!(
        list.list(),
        Some(vec!["npm run dev".into(), "sleep 75; echo done".into()])
    );
}

#[test]
fn a_marker_from_an_outer_codex_does_not_make_every_child_a_command() {
    let list = Proc::new();
    let outer = ["CODEX_TOOL_CALL_ID=outer"];
    list.add(91, CODEX, "sh", &["/bin/sh", "other-hook"], &outer);
    let inner = ["CODEX_TOOL_CALL_ID=inner"];
    list.add(30, CODEX, "sh", &["/bin/sh", "-c", "make"], &inner);
    assert_eq!(
        super::list(list.0.path(), HOOK, "outer"),
        Some(vec!["make".into()])
    );
}

#[test]
fn codex_is_found_behind_a_shell_and_its_absence_lists_nothing() {
    let list = Proc::new();
    list.add(
        30,
        CODEX,
        "sh",
        &["sh", "-c", "make"],
        &["CODEX_TOOL_CALL_ID=c"],
    );
    list.add(89, CODEX, "sh", &["sh", "-c", "slopctl worker-hook"], &[]);
    list.add(HOOK, 89, "slopctl", &["slopctl", "worker-hook"], &[]);
    assert_eq!(list.list(), Some(vec!["make".into()]));
    list.add(HOOK, 1, "slopctl", &["slopctl", "worker-hook"], &[]);
    assert_eq!(list.list(), None);
    assert_eq!(super::list(Path::new("/nonexistent"), HOOK, ""), None);
}

#[test]
fn a_process_that_exits_while_the_list_is_read_is_left_out() {
    let list = Proc::new();
    for (pid, gone) in [(30, "environ"), (31, "cmdline"), (32, "stat")] {
        list.add(
            pid,
            CODEX,
            "sh",
            &["sh", "-c", "make"],
            &["CODEX_TOOL_CALL_ID=c"],
        );
        fs::remove_file(list.0.path().join(pid.to_string()).join(gone)).unwrap();
    }
    // A zombie still has a parent, but no environment.
    list.add(33, CODEX, "sh", &[], &[]);
    assert_eq!(list.list(), Some(vec![]));
}

#[test]
fn a_long_command_is_cut() {
    let list = Proc::new();
    let script = "é".repeat(MAX_TEXT + 1);
    list.add(
        30,
        CODEX,
        "sh",
        &["sh", "-c", &script],
        &["CODEX_TOOL_CALL_ID=c"],
    );
    let text = list.list().unwrap().remove(0);
    assert_eq!(text.chars().count(), MAX_TEXT + 1);
}
