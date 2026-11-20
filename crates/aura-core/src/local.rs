use crate::status::{Parser, Status};
use aura_holder::{read_frame, write_frame, CREDIT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn root() -> Result<PathBuf> {
    let root = match std::env::var_os("AURA_APIS_RUNTIME") {
        Some(path) => PathBuf::from(path),
        None => std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .ok_or("set XDG_RUNTIME_DIR or AURA_APIS_RUNTIME to a private runtime directory")?
            .join("aura-apis"),
    };
    match DirBuilder::new().mode(0o700).create(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let info = fs::symlink_metadata(&root)?;
    if !info.is_dir() || info.mode() & 0o077 != 0 {
        return Err("runtime directory must be a private directory (0700)".into());
    }
    Ok(root)
}

fn connect(path: &Path, request: &[u8]) -> Result<Vec<u8>> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    write_frame(&mut stream, request)?;
    Ok(read_frame(&mut stream)?)
}

pub fn call(method: &str, params: Value) -> Result<(Value, Vec<u8>)> {
    let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    let mut stream = UnixStream::connect(root()?.join("core.sock"))?;
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    write_frame(&mut stream, &serde_json::to_vec(&request)?)?;
    let response: Value = serde_json::from_slice(&read_frame(&mut stream)?)?;
    if let Some(error) = response.pointer("/error/message").and_then(Value::as_str) {
        return Err(error.to_owned().into());
    }
    let result = response.get("result").ok_or("missing RPC result")?.clone();
    let data = if result.get("binary") == Some(&Value::Bool(true)) {
        read_frame(&mut stream)?
    } else {
        Vec::new()
    };
    Ok((result, data))
}

#[derive(Clone, Serialize, Deserialize)]
struct Tile {
    id: String,
    cwd: PathBuf,
    space: String,
    tab: String,
}

#[derive(Default, Deserialize, Serialize)]
struct Agent {
    offset: u64,
    status: Status,
    #[serde(skip)]
    parser: Parser,
}

fn tile_id(params: &Value) -> Result<&str> {
    let id = params
        .get("tile")
        .and_then(Value::as_str)
        .ok_or("tile id required")?;
    if !id.starts_with('t') || id.len() < 2 || !id[1..].bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid tile id".into());
    }
    Ok(id)
}

fn holder(root: &Path, id: &str, request: &[u8]) -> Result<Vec<u8>> {
    let data = connect(&root.join(id).join("pty"), request)?;
    match data.split_first() {
        Some((0, body)) => Ok(body.to_vec()),
        Some((1, body)) => Err(String::from_utf8_lossy(body).into_owned().into()),
        _ => Err("invalid holder reply".into()),
    }
}

struct Chunk {
    start: u64,
    end: u64,
    exited: bool,
    bytes: Vec<u8>,
}

fn read(root: &Path, id: &str, offset: u64) -> Result<Chunk> {
    let mut request = vec![b'r'];
    request.extend(offset.to_be_bytes());
    let data = holder(root, id, &request)?;
    if data.len() < 17 || data.len() > 17 + CREDIT {
        return Err("invalid terminal chunk".into());
    }
    Ok(Chunk {
        exited: data[0] != 0,
        start: u64::from_be_bytes(data[1..9].try_into()?),
        end: u64::from_be_bytes(data[9..17].try_into()?),
        bytes: data[17..].to_vec(),
    })
}

fn create(root: &Path, params: &Value) -> Result<Tile> {
    let id = format!(
        "t{}",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    let tile = Tile {
        id,
        cwd: fs::canonicalize(params.get("cwd").and_then(Value::as_str).unwrap_or("."))?,
        space: params
            .get("space")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned(),
        tab: params
            .get("tab")
            .and_then(Value::as_str)
            .unwrap_or("shell")
            .to_owned(),
    };
    let dir = root.join(&tile.id);
    fs::create_dir(&dir)?;
    let started = (|| -> Result<()> {
        fs::write(dir.join("tile.json"), serde_json::to_vec(&tile)?)?;
        let executable = std::env::current_exe()?.with_file_name("aura-holder");
        let mut process = Command::new(executable)
            .arg(dir.join("pty"))
            .arg(&tile.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let result = loop {
            if process.try_wait()?.is_some() {
                break Err("holder exited before startup".into());
            }
            if dir.join("pty").exists() {
                break Ok(());
            }
            if Instant::now() >= deadline {
                let _ = process.kill();
                break Err("holder startup timed out".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        std::thread::spawn(move || {
            let _ = process.wait();
        });
        result
    })();
    if let Err(error) = started {
        let _ = fs::remove_dir_all(dir);
        return Err(error);
    }
    Ok(tile)
}

fn tiles(root: &Path) -> Result<Vec<Tile>> {
    let mut tiles = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            if let Ok(bytes) = fs::read(entry.path().join("tile.json")) {
                tiles.push(serde_json::from_slice::<Tile>(&bytes)?);
            }
        }
    }
    tiles.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(tiles)
}

fn sample(root: &Path, id: &str, agent: &mut Agent) -> Result<Status> {
    let chunk = read(root, id, agent.offset)?;
    if chunk.start != agent.offset {
        agent.parser = Parser::default();
        agent.parser.status = agent.status;
    }
    agent.parser.feed(&chunk.bytes);
    let offset = chunk.start + chunk.bytes.len() as u64;
    let status = agent.parser.status;
    if status != agent.status {
        let dir = root.join(id);
        let persisted = json!({"offset":offset,"status":status});
        fs::write(dir.join("agent.tmp"), serde_json::to_vec(&persisted)?)?;
        fs::rename(dir.join("agent.tmp"), dir.join("agent.json"))?;
    }
    agent.offset = offset;
    agent.status = status;
    Ok(status)
}

type Agents = Mutex<HashMap<String, Arc<Mutex<Agent>>>>;

fn agent_for(agents: &Agents, root: &Path, id: &str) -> Arc<Mutex<Agent>> {
    let mut entries = agents.lock().unwrap();
    Arc::clone(
        entries
            .entry(id.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(load_agent(root, id)))),
    )
}

fn dispatch(
    root: &Path,
    agents: &Agents,
    method: &str,
    params: &Value,
) -> Result<(Value, Option<Vec<u8>>)> {
    let result = match method {
        "ping" => json!({"version":1}),
        "tile.create" => json!(create(root, params)?),
        "tile.list" => json!(tiles(root)?),
        "tile.get" => {
            let id = tile_id(params)?;
            let metadata = fs::read(root.join(id).join("tile.json"))?;
            let agent = agent_for(agents, root, id);
            let status = sample(root, id, &mut agent.lock().unwrap())?;
            json!({"tile":serde_json::from_slice::<Value>(&metadata)?,"status":status})
        }
        "tile.read" => {
            let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0);
            let chunk = read(root, tile_id(params)?, offset)?;
            return Ok((
                json!({"binary":true,"offset":chunk.start,"end":chunk.end,"exited":chunk.exited}),
                Some(chunk.bytes),
            ));
        }
        "tile.send" => {
            let text = params
                .get("text")
                .and_then(Value::as_str)
                .ok_or("text required")?;
            if text.len() > CREDIT {
                return Err("terminal input exceeds credit".into());
            }
            let mut request = vec![b'w'];
            request.extend(text.as_bytes());
            holder(root, tile_id(params)?, &request)?;
            json!({"accepted":text.len()})
        }
        "tile.resize" => {
            let mut request = vec![b's'];
            for dimension in ["rows", "cols"] {
                let size = params
                    .get(dimension)
                    .and_then(Value::as_u64)
                    .ok_or("missing PTY dimension")?;
                if !(1..=1000).contains(&size) {
                    return Err("PTY dimensions must be 1–1000".into());
                }
                request.extend((size as u16).to_be_bytes());
            }
            holder(root, tile_id(params)?, &request)?;
            json!({"resized":true})
        }
        _ => return Err("unknown method".into()),
    };
    Ok((result, None))
}

fn load_agent(root: &Path, id: &str) -> Agent {
    let mut agent: Agent = fs::read(root.join(id).join("agent.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    agent.parser.status = agent.status;
    agent
}

pub fn serve() -> Result<()> {
    let root = root()?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("core.lock"))?;
    lock.try_lock()?;
    let socket = root.join("core.sock");
    match fs::remove_file(&socket) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let listener = UnixListener::bind(socket)?;
    let agents = Arc::new(Agents::default());
    let sampler = Arc::clone(&agents);
    let runtime = root.clone();
    std::thread::spawn(move || loop {
        if let Ok(tiles) = tiles(&runtime) {
            for tile in tiles {
                let agent = agent_for(&sampler, &runtime, &tile.id);
                if let Ok(mut agent) = agent.try_lock() {
                    let _ = sample(&runtime, &tile.id, &mut agent);
                };
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    });
    for stream in listener.incoming() {
        let mut stream = stream?;
        let root = root.clone();
        let agents = Arc::clone(&agents);
        std::thread::spawn(move || {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            let Ok(frame) = read_frame(&mut stream) else {
                return;
            };
            let request: Value = serde_json::from_slice(&frame).unwrap_or_default();
            let id = &request["id"];
            let operation = request.get("method").and_then(Value::as_str).unwrap_or("");
            let (reply, binary) = match dispatch(&root, &agents, operation, &request["params"]) {
                Ok((result, binary)) => (json!({"jsonrpc":"2.0","id":id,"result":result}), binary),
                Err(error) => (
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":error.to_string()}}),
                    None,
                ),
            };
            if let Ok(bytes) = serde_json::to_vec(&reply) {
                if write_frame(&mut stream, &bytes).is_ok() {
                    if let Some(binary) = binary {
                        let _ = write_frame(&mut stream, &binary);
                    }
                }
            }
        });
    }
    Ok(())
}
