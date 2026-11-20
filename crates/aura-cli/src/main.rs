#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use aura_core::local::call;
    use serde_json::json;
    use std::io::Write;
    use std::time::{Duration, Instant};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let text = |index| {
        args.get(index)
            .map(String::as_str)
            .ok_or("missing argument")
    };
    let (method, params) = match args.first().map(String::as_str) {
        Some("--skill" | "--help") | None => {
            println!(
                "{}",
                json!({
                    "app":"AURA APIS","commands":[
                        "apis ping","apis tile create [cwd] [space] [tab]","apis tile list",
                        "apis run TILE COMMAND","apis send TILE TEXT","apis keys TILE KEY",
                        "apis wait TILE STATE [SECONDS]","apis read TILE [OFFSET]","apis get TILE",
                        "apis tile resize TILE ROWS COLS"
                    ],"states":["working","blocked","done","idle","unknown"]
                })
            );
            return Ok(());
        }
        Some("ping") => ("ping", json!({})),
        Some("tile") => match text(1)? {
            "create" => (
                "tile.create",
                json!({
                    "cwd":args.get(2).cloned().unwrap_or(std::env::current_dir()?.display().to_string()),
                    "space":args.get(3),"tab":args.get(4)
                }),
            ),
            "list" => ("tile.list", json!({})),
            "resize" => (
                "tile.resize",
                json!({
                    "tile":text(2)?,"rows":text(3)?.parse::<u16>()?,"cols":text(4)?.parse::<u16>()?
                }),
            ),
            _ => return Err("unknown tile command".into()),
        },
        Some("get") => ("tile.get", json!({"tile":text(1)?})),
        Some("send") => ("tile.send", json!({"tile":text(1)?,"text":text(2)?})),
        Some("run") => (
            "tile.send",
            json!({"tile":text(1)?,"text":format!("{}\n", text(2)?)}),
        ),
        Some("keys") => {
            let key = match text(2)? {
                "enter" => "\r",
                "tab" => "\t",
                "escape" => "\x1b",
                "ctrl+c" => "\x03",
                "ctrl+d" => "\x04",
                "up" => "\x1b[A",
                "down" => "\x1b[B",
                "left" => "\x1b[D",
                "right" => "\x1b[C",
                _ => return Err("unsupported key".into()),
            };
            ("tile.send", json!({"tile":text(1)?,"text":key}))
        }
        Some("read") => {
            let offset = args
                .get(2)
                .map(|value| value.parse::<u64>())
                .transpose()?
                .unwrap_or(0);
            let (metadata, bytes) = call("tile.read", json!({"tile":text(1)?,"offset":offset}))?;
            std::io::stdout().write_all(&bytes)?;
            eprintln!("{metadata}");
            return Ok(());
        }
        Some("wait") => {
            let target = text(2)?;
            if !["working", "blocked", "done", "idle", "unknown"].contains(&target) {
                return Err("invalid agent state".into());
            }
            let seconds = args
                .get(3)
                .map(|value| value.parse::<u32>())
                .transpose()?
                .unwrap_or(30);
            let deadline = Instant::now() + Duration::from_secs(seconds.into());
            loop {
                let (value, _) = call("tile.get", json!({"tile":text(1)?}))?;
                if value["status"].as_str() == Some(target) {
                    println!("{value}");
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err("agent wait timed out".into());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        _ => return Err("unknown command; see apis --help".into()),
    };
    println!("{}", call(method, params)?.0);
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    eprintln!("The CLI transport currently requires Unix sockets.");
    std::process::exit(1);
}
