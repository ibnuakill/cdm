use cdm_ipc::{decode_line, encode_line, AddDownloadRequest, IpcMessage, DEFAULT_IPC_ADDR};
use iced::futures::channel::mpsc;
use iced::futures::SinkExt;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub async fn run_ipc_server(ui_tx: mpsc::Sender<AddDownloadRequest>) {
    let Ok(listener) = TcpListener::bind(DEFAULT_IPC_ADDR).await else {
        return;
    };

    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let tx = ui_tx.clone();
        tokio::spawn(async move {
            let _ = handle_client(stream, tx).await;
        });
    }
}

async fn handle_client(
    stream: TcpStream,
    mut ui_tx: mpsc::Sender<AddDownloadRequest>,
) -> std::io::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();

    if reader.read_line(&mut line).await? == 0 {
        return Ok(());
    }

    let reply = match decode_line(&line) {
        Ok(IpcMessage::Ping) => IpcMessage::Pong,
        Ok(IpcMessage::AddDownload(req)) => match ui_tx.send(req).await {
            Ok(()) => IpcMessage::Ack {
                ok: true,
                message: Some("Ditambahkan ke antrean CDM".into()),
            },
            Err(err) => IpcMessage::Ack {
                ok: false,
                message: Some(format!("Gagal meneruskan ke UI: {err}")),
            },
        },
        Ok(other) => IpcMessage::Ack {
            ok: false,
            message: Some(format!("Pesan tidak didukung: {other:?}")),
        },
        Err(err) => IpcMessage::Ack {
            ok: false,
            message: Some(format!("Format pesan tidak valid: {err}")),
        },
    };

    if let Ok(bytes) = encode_line(&reply) {
        write_half.write_all(&bytes).await?;
        write_half.flush().await?;
    }

    Ok(())
}
