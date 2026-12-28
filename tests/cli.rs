//! Runs the real binary and checks its output and exit status.

use std::{
    fs,
    io::Write,
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

use tempfile::TempDir;

/// A small tree: `a.txt`, `sub/b.rs`, plus an ignored, a hidden and a binary file.
fn tree() -> TempDir {
    let dir = TempDir::new().unwrap();
    let write = |path: &str, contents: &[u8]| {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    };
    write("a.txt", b"one\nfoo two foo\nthree\nfour\nFoo five\n");
    write("sub/b.rs", b"foo\nbar\n");
    write(".gitignore", b"ignored\n");
    write("ignored", b"foo\n");
    write(".hidden", b"foo\n");
    write("binary", b"foo\0bar\n");
    dir
}

struct Outcome {
    stdout: String,
    stderr: String,
    code: i32,
}

fn run_with_stdin(dir: &TempDir, args: &[&str], stdin: Option<&str>) -> Outcome {
    let mut child = Command::new(env!("CARGO_BIN_EXE_siftr"))
        .current_dir(dir.path())
        .args(args)
        .env_remove("NO_COLOR")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(text) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    Outcome {
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
        code: output.status.code().unwrap(),
    }
}

/// Runs siftr on [`tree`] with sorted output and returns what it printed.
#[track_caller]
fn stdout(args: &[&str]) -> String {
    let outcome = run_with_stdin(&tree(), &[&["--sort"], args].concat(), None);
    assert_eq!(outcome.stderr, "");
    outcome.stdout
}

#[test]
fn searches_the_current_directory_by_default() {
    assert_eq!(stdout(&["foo"]), "a.txt:2:foo two foo\nsub/b.rs:1:foo\n");
}

#[test]
fn paths_are_printed_as_they_were_given() {
    assert_eq!(stdout(&["bar", "./sub"]), "./sub/b.rs:2:bar\n");
}

#[test]
fn a_single_file_is_printed_without_its_name() {
    assert_eq!(stdout(&["bar", "sub/b.rs"]), "2:bar\n");
    assert_eq!(stdout(&["-N", "bar", "sub/b.rs"]), "bar\n");
}

#[test]
fn exit_status_tells_match_from_no_match_from_error() {
    let t = tree();
    assert_eq!(run_with_stdin(&t, &["foo"], None).code, 0);
    assert_eq!(run_with_stdin(&t, &["nothing"], None).code, 1);
    assert_eq!(run_with_stdin(&t, &["("], None).code, 2);
    assert_eq!(run_with_stdin(&t, &[], None).code, 2);
}

#[test]
fn a_missing_path_is_reported_but_does_not_stop_the_search() {
    let outcome = run_with_stdin(&tree(), &["bar", "sub", "gone"], None);
    assert_eq!(outcome.stdout, "sub/b.rs:2:bar\n");
    assert!(
        outcome.stderr.starts_with("siftr: gone: "),
        "{}",
        outcome.stderr
    );
    assert_eq!(outcome.code, 2);
}

#[test]
fn matching_flags_reach_the_matcher() {
    assert_eq!(stdout(&["-i", "FOO FIVE"]), "a.txt:5:Foo five\n");
    assert_eq!(stdout(&["-S", "foo f"]), "a.txt:5:Foo five\n");
    assert_eq!(stdout(&["-F", "o."]), "");
    assert_eq!(stdout(&["-w", "t[a-z]o"]), "a.txt:2:foo two foo\n");
    assert_eq!(stdout(&["-v", "o", "a.txt"]), "3:three\n");
    assert_eq!(
        stdout(&["-e", "bar", "-e", "three"]),
        "a.txt:3:three\nsub/b.rs:2:bar\n"
    );
}

#[test]
fn with_e_every_positional_argument_is_a_path() {
    assert_eq!(stdout(&["-e", "bar", "sub"]), "sub/b.rs:2:bar\n");
}

#[test]
fn count_and_files_with_matches() {
    assert_eq!(stdout(&["-c", "-i", "foo"]), "a.txt:2\nsub/b.rs:1\n");
    assert_eq!(stdout(&["-c", "o", "a.txt"]), "4\n");
    assert_eq!(stdout(&["-l", "foo"]), "a.txt\nsub/b.rs\n");
}

#[test]
fn only_matching_prints_every_match() {
    assert_eq!(stdout(&["-o", "foo|two", "a.txt"]), "2:foo\n2:two\n2:foo\n");
}

#[test]
fn max_count_is_per_file() {
    assert_eq!(stdout(&["-m1", "o"]), "a.txt:1:one\nsub/b.rs:1:foo\n");
}

#[test]
fn context_uses_dashes_and_separators() {
    assert_eq!(
        stdout(&["-C1", "foo"]),
        "a.txt-1-one\na.txt:2:foo two foo\na.txt-3-three\n--\nsub/b.rs:1:foo\nsub/b.rs-2-bar\n"
    );
    assert_eq!(stdout(&["-A1", "two", "a.txt"]), "2:foo two foo\n3-three\n");
    assert_eq!(stdout(&["-B1", "two", "a.txt"]), "1-one\n2:foo two foo\n");
}

#[test]
fn quiet_prints_nothing() {
    let outcome = run_with_stdin(&tree(), &["-q", "foo"], None);
    assert_eq!((outcome.stdout.as_str(), outcome.code), ("", 0));
}

#[test]
fn file_selection_flags() {
    assert_eq!(
        stdout(&["-l", "--hidden", "foo"]),
        ".hidden\na.txt\nsub/b.rs\n"
    );
    assert_eq!(
        stdout(&["-l", "--no-ignore", "foo"]),
        "a.txt\nignored\nsub/b.rs\n"
    );
    assert_eq!(stdout(&["-l", "-g", "*.rs", "foo"]), "sub/b.rs\n");
    assert_eq!(stdout(&["-l", "-g", "!*.rs", "foo"]), "a.txt\n");
    assert_eq!(stdout(&["-l", "-t", "rust", "foo"]), "sub/b.rs\n");
}

#[test]
fn an_unknown_type_is_an_error() {
    let outcome = run_with_stdin(&tree(), &["-t", "nope", "foo"], None);
    assert_eq!(outcome.code, 2);
    assert!(outcome.stderr.contains("nope"), "{}", outcome.stderr);
}

#[test]
fn binary_files_are_skipped_unless_named() {
    assert_eq!(stdout(&["foo", "binary"]), "binary: binary file matches\n");
    assert_eq!(stdout(&["-a", "bar", "binary"]), "1:foo\0bar\n");
}

#[test]
fn standard_input() {
    let t = tree();
    assert_eq!(run_with_stdin(&t, &["b"], Some("a\nb\n")).stdout, "b\n");
    assert_eq!(
        run_with_stdin(&t, &["-n", "b"], Some("a\nb\n")).stdout,
        "2:b\n"
    );
    assert_eq!(
        run_with_stdin(&t, &["b", "-"], Some("a\nb\n")).stdout,
        "b\n"
    );
}

/// Editors and other programs often run commands with a socket for standard
/// input that they neither write to nor close.
#[test]
fn an_idle_socket_on_standard_input_is_not_waited_for() {
    let t = tree();
    let (_open, stdin) = UnixStream::pair().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_siftr"))
        .current_dir(t.path())
        .args(["-l", "bar"])
        .stdin(OwnedFd::from(stdin))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("still waiting for standard input");
        }
        sleep(Duration::from_millis(10));
    }
    assert_eq!(child.wait_with_output().unwrap().stdout, b"sub/b.rs\n");
}

#[test]
fn colour_and_heading() {
    assert_eq!(
        stdout(&["--color=always", "foo", "sub", "a.txt"]),
        "\x1b[35ma.txt\x1b[0m:\x1b[32m2\x1b[0m:\x1b[1;31mfoo\x1b[0m two \x1b[1;31mfoo\x1b[0m\n\
         \x1b[35msub/b.rs\x1b[0m:\x1b[32m1\x1b[0m:\x1b[1;31mfoo\x1b[0m\n"
    );
    assert_eq!(
        stdout(&["--heading", "foo"]),
        "a.txt\n2:foo two foo\n\nsub/b.rs\n1:foo\n"
    );
}

#[test]
fn a_closed_pipe_ends_the_search_quietly() {
    let t = tree();
    fs::write(t.path().join("big"), "foo\n".repeat(200_000)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_siftr"))
        .current_dir(t.path())
        .args(["foo", "."])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
}
