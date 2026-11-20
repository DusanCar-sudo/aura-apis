#![cfg(unix)]

use serde_json::Value;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Runtime {
    root: PathBuf,
    daemon: Option<Child>,
    groups: Vec<u32>,
}

impl Runtime {
    fn start(&mut self) {
        let core = Path::new(env!("CARGO_BIN_EXE_apis")).with_file_name("aura-core");
        let process = Command::new(core)
            .env("AURA_APIS_RUNTIME", &self.root)
            .env("SHELL", "/bin/sh")
            .process_group(0)
            .spawn()
            .expect("build the workspace before running the restart test");
        self.groups.push(process.id());
        self.daemon = Some(process);
        for _ in 0..100 {
            if self.invoke(&["tile", "list"]).status.success() {
                return;
            }
            if self.daemon.as_mut().unwrap().try_wait().unwrap().is_some() {
                panic!("daemon exited before accepting connections");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("daemon did not accept connections");
    }

    fn invoke(&self, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_apis"))
            .env("AURA_APIS_RUNTIME", &self.root)
            .args(args)
            .output()
            .unwrap()
    }

    fn cli(&self, args: &[&str]) -> Vec<u8> {
        let output = self.invoke(args);
        assert!(
            output.status.success(),
            "{:?}: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn crash(&mut self) {
        if let Some(mut daemon) = self.daemon.take() {
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.crash();
        for group in &self.groups {
            let _ = Command::new("kill")
                .args(["-TERM", "--", &format!("-{group}")])
                .stderr(Stdio::null())
                .status();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
#[ignore = "requires Unix socket binding and a workspace build"]
fn live_pty_and_agent_status_survive_daemon_crash() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = PathBuf::from(format!("/tmp/aura-{}-{stamp}", std::process::id()));
    DirBuilder::new().mode(0o700).create(&root).unwrap();
    let mut runtime = Runtime {
        root,
        daemon: None,
        groups: Vec::new(),
    };
    runtime.start();
    let tile: Value = serde_json::from_slice(&runtime.cli(&["tile", "create"])).unwrap();
    let id = tile["id"].as_str().unwrap();
    runtime.cli(&[
        "run",
        id,
        r"TOKEN=holder_survived; printf '\033]7501;working\007'",
    ]);
    runtime.cli(&["wait", id, "working", "5"]);
    runtime.crash();
    runtime.start();
    runtime.cli(&["wait", id, "working", "5"]);
    runtime.cli(&[
        "run",
        id,
        r#"printf 'VALUE:%s\n' "$TOKEN"; printf '\033]7501;done\007'"#,
    ]);
    runtime.cli(&["wait", id, "done", "5"]);
    let output = runtime.cli(&["read", id]);
    assert!(String::from_utf8_lossy(&output).contains("VALUE:holder_survived"));
    runtime.cli(&["keys", id, "ctrl+d"]);
}
