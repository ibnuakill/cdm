//! Mode native messaging host di dalam binary cdm-app.exe.
//!
//! Chrome/Edge/Brave menjalankan exe ini dengan argumen origin
//! (`chrome-extension://<id>/`) — kalau argumen itu ada, kita masuk mode
//! stdio native messaging, bukan GUI.

use cdm_ipc::{decode_line, encode_line, IpcMessage, DEFAULT_IPC_ADDR};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// Apakah proses dijalankan sebagai native messaging host.
pub fn is_nmhost_invocation(args: &[String]) -> bool {
    args.iter()
        .any(|a| a.starts_with("chrome-extension://") || a == "--nmhost")
}

fn read_native_message() -> io::Result<Option<IpcMessage>> {
    let mut len_buf = [0u8; 4];
    match io::stdin().read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }

    let len = u32::from_ne_bytes(len_buf) as usize;
    let mut payload = vec![0u8; len];
    io::stdin().read_exact(&mut payload)?;

    let msg = serde_json::from_slice(&payload)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(msg))
}

fn write_native_message(msg: &IpcMessage) -> io::Result<()> {
    let payload = serde_json::to_vec(msg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let len_bytes = (payload.len() as u32).to_ne_bytes();

    let mut stdout = io::stdout().lock();
    stdout.write_all(&len_bytes)?;
    stdout.write_all(&payload)?;
    stdout.flush()
}

fn spawn_app() -> bool {
    // Satu binary: spawn diri sendiri tanpa argumen native-messaging.
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    // Jangan warisi pipe stdio milik Chrome ke proses GUI.
    use std::process::Stdio;
    std::process::Command::new(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

fn forward_to_app(msg: &IpcMessage) -> IpcMessage {
    let addr = DEFAULT_IPC_ADDR.parse().expect("valid static IPC address");
    let stream = match TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
        Ok(s) => s,
        Err(err) => {
            // Aplikasi belum jalan: nyalakan otomatis lalu tunggu siap.
            if !spawn_app() {
                return IpcMessage::Ack {
                    ok: false,
                    message: Some(format!("Aplikasi CDM belum berjalan ({err})")),
                };
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            loop {
                std::thread::sleep(Duration::from_millis(300));
                if let Ok(s) = TcpStream::connect_timeout(&addr, Duration::from_secs(1)) {
                    break s;
                }
                if std::time::Instant::now() >= deadline {
                    return IpcMessage::Ack {
                        ok: false,
                        message: Some("Aplikasi CDM gagal dijalankan otomatis".into()),
                    };
                }
            }
        }
    };

    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut writer = match stream.try_clone() {
        Ok(w) => w,
        Err(err) => {
            return IpcMessage::Ack {
                ok: false,
                message: Some(format!("Gagal clone socket IPC: {err}")),
            };
        }
    };

    let encoded = match encode_line(msg) {
        Ok(b) => b,
        Err(err) => {
            return IpcMessage::Ack {
                ok: false,
                message: Some(format!("Gagal serialize pesan IPC: {err}")),
            };
        }
    };

    if let Err(err) = writer.write_all(&encoded).and_then(|_| writer.flush()) {
        return IpcMessage::Ack {
            ok: false,
            message: Some(format!("Gagal mengirim pesan ke CDM: {err}")),
        };
    }

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) => IpcMessage::Ack {
            ok: false,
            message: Some("Koneksi IPC ditutup oleh CDM".into()),
        },
        Ok(_) => decode_line(&line).unwrap_or_else(|err| IpcMessage::Ack {
            ok: false,
            message: Some(format!("Response IPC tidak valid: {err}")),
        }),
        Err(err) => IpcMessage::Ack {
            ok: false,
            message: Some(format!("Gagal membaca response CDM: {err}")),
        },
    }
}

/// Loop native messaging (dipanggil dari main saat mode nmhost).
pub fn run() -> io::Result<()> {
    while let Some(msg) = read_native_message()? {
        let reply = forward_to_app(&msg);
        write_native_message(&reply)?;
    }
    Ok(())
}
