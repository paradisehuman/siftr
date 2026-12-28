//! Generates random trees full of random ignore files and checks that siftr
//! would search exactly the files `git` considers not ignored.

use std::{collections::BTreeSet, fs, ops::ControlFlow, path::Path, process::Command, sync::Mutex};

use siftr::walk::{WalkOptions, WalkResult, walk};

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }

    fn rule(&mut self) -> String {
        let atoms = [
            "a",
            "b",
            "c",
            "*",
            "?",
            "**",
            "[ab]",
            "[!a]",
            "[a-",
            "a*",
            "*b",
            "**a",
            "a**",
            "\\a",
            "[[:alpha:]]",
            "ab",
        ];
        let mut rule = String::new();
        rule += self.pick(&["", "", "", "!", "!", "#", "\\"]);
        rule += self.pick(&["", "", "", "/", "**/"]);
        for i in 0..1 + self.below(3) {
            if i > 0 {
                rule += "/";
            }
            rule += self.pick(&atoms);
        }
        rule += self.pick(&["", "", "", "/", "/**", " ", "\r"]);
        rule
    }

    fn fill(&mut self, dir: &Path, depth: usize) {
        fs::create_dir_all(dir).unwrap();
        if self.below(3) > 0 || depth == 0 {
            let rules: Vec<String> = (0..1 + self.below(4)).map(|_| self.rule()).collect();
            fs::write(dir.join(".gitignore"), rules.join("\n") + "\n").unwrap();
        }
        for name in ["a", "b", "c", "ab", "bab"] {
            match self.below(4) {
                0 | 1 if depth < 3 => self.fill(&dir.join(name), depth + 1),
                0..=2 => fs::write(dir.join(name), "").unwrap(),
                _ => {}
            }
        }
    }
}

fn siftr_files(root: &Path) -> BTreeSet<String> {
    let found = Mutex::new(BTreeSet::new());
    let opts = WalkOptions {
        hidden: true,
        use_ignore_files: true,
        threads: 2,
        filters: vec![],
    };
    walk(&[root.into()], &opts, || {
        |result: WalkResult| {
            let path = result.unwrap().path;
            let path = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            found.lock().unwrap().insert(path);
            ControlFlow::Continue(())
        }
    });
    found.into_inner().unwrap()
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn compare(shard: u64) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    git(root, &["init", "-q"]);
    for round in 0..75 {
        let mut random = Random(0x9e37_79b9_7f4a_7c15 ^ (shard * 1000 + round + 1));
        for entry in fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.ends_with(".git") {
                fs::remove_dir_all(path).unwrap();
            } else if path.is_file() {
                fs::remove_file(path).unwrap();
            }
        }
        random.fill(root, 0);
        // The machine's own global excludes must not influence the result.
        let args = [
            "-c",
            "core.excludesFile=/dev/null",
            "ls-files",
            "-o",
            "-z",
            "--exclude-standard",
        ];
        let expected: BTreeSet<String> = git(root, &args)
            .split_terminator('\0')
            .map(String::from)
            .collect();
        let actual = siftr_files(root);
        if actual != expected {
            let kept = temp.keep();
            panic!(
                "shard {shard} round {round}, tree kept at {}\nonly siftr: {:?}\nonly git: {:?}",
                kept.display(),
                actual.difference(&expected).collect::<Vec<_>>(),
                expected.difference(&actual).collect::<Vec<_>>()
            );
        }
    }
}

// Separate tests, so that the harness runs them in parallel.
#[test]
fn agrees_with_git_shard_1() {
    compare(1);
}

#[test]
fn agrees_with_git_shard_2() {
    compare(2);
}

#[test]
fn agrees_with_git_shard_3() {
    compare(3);
}

#[test]
fn agrees_with_git_shard_4() {
    compare(4);
}
