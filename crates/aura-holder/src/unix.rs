use aura_holder::{read_frame, write_frame, CREDIT};
use portable_pty::{CommandBuilder, PtySize};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixListener;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

const RETENTION: usize = 2 << 20;

#[derive(Default)]
struct Capture {
    end: u64,
    data: VecDeque<u8>,
    exited: bool,
}

impl Capture {
    fn append(&mut self, bytes: &[u8]) {
        self.end += bytes.len() as u64;
        let overflow = (self.data.len() + bytes.len()).saturating_sub(RETENTION);
        self.data.drain(..overflow);
        self.data.extend(bytes);
    }

    fn read(&self, offset: u64) -> Vec<u8> {
        let start = self.end - self.data.len() as u64;
        let cursor = offset.clamp(start, self.end);
        let mut result = vec![0, u8::from(self.exited)];
        result.extend(cursor.to_be_bytes());
        result.extend(self.end.to_be_bytes());
        result.extend(
            self.data
                .iter()
                .skip((cursor - start) as usize)
                .take(CREDIT),
        );
        result
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let socket = args.next().ok_or("holder socket required")?;
    let cwd = args.next().ok_or("working directory required")?;
    let pair = portable_pty::native_pty_system().openpty(size(30, 100))?;
    let mut shell =
        CommandBuilder::new(std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
    shell.cwd(cwd);
    shell.env("TERM", "xterm-256color");
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let mut child = pair.slave.spawn_command(shell)?;
    drop(pair.slave);

    let capture = Arc::new(Mutex::new(Capture::default()));
    let recording = Arc::clone(&capture);
    std::thread::spawn(move || {
        let mut buffer = [0; 8192];
        while let Ok(count @ 1..) = reader.read(&mut buffer) {
            recording.lock().unwrap().append(&buffer[..count]);
        }
        recording.lock().unwrap().exited = true;
    });
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    let (input, pending) = mpsc::sync_channel::<Vec<u8>>(8);
    std::thread::spawn(move || {
        for bytes in pending {
            if writer.write_all(&bytes).is_err() {
                break;
            }
        }
    });

    let listener = UnixListener::bind(socket)?;
    for connection in listener.incoming() {
        let Ok(mut stream) = connection else { continue };
        let timeout = Some(Duration::from_millis(500));
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
        let Ok(request) = read_frame(&mut stream) else {
            continue;
        };
        let result = match request.as_slice() {
            [b'r', offset @ ..] if offset.len() == 8 => {
                let offset = u64::from_be_bytes(offset.try_into()?);
                Ok(capture.lock().unwrap().read(offset))
            }
            [b'w', data @ ..] if data.len() <= CREDIT => input
                .try_send(data.to_vec())
                .map(|()| vec![0])
                .map_err(io::Error::other),
            [b's', r1, r2, c1, c2] => pair
                .master
                .resize(size(
                    u16::from_be_bytes([*r1, *r2]),
                    u16::from_be_bytes([*c1, *c2]),
                ))
                .map(|()| vec![0])
                .map_err(io::Error::other),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid holder request",
            )),
        };
        let response = result.unwrap_or_else(|error| {
            let mut bytes = vec![1];
            bytes.extend(error.to_string().bytes());
            bytes
        });
        let _ = write_frame(&mut stream, &response);
    }
    Ok(())
}

fn size(rows: u16, cols: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_credit_limited_and_recover_from_overrun() {
        let mut capture = Capture::default();
        for _ in 0..(RETENTION / CREDIT + 1) {
            capture.append(&[b'x'; CREDIT]);
        }
        let chunk = capture.read(0);
        assert_eq!(chunk.len(), CREDIT + 18);
        assert_eq!(
            u64::from_be_bytes(chunk[2..10].try_into().unwrap()),
            CREDIT as u64
        );
        assert_eq!(capture.read(u64::MAX).len(), 18);
    }
}
