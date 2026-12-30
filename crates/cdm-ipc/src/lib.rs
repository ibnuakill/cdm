use serde::{Deserialize, Serialize};

pub const DEFAULT_IPC_ADDR: &str = "127.0.0.1:47391";

/// Permintaan download yang dikirim dari browser extension via Native Messaging Host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddDownloadRequest {
    pub url: String,
    pub filename: Option<String>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    /// Pilihan kualitas YouTube (itag) dari tombol unduh di halaman.
    #[serde(default)]
    pub itag: Option<u32>,
}

/// Pesan IPC antara `cdm-nmhost` dan `cdm-app`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcMessage {
    Ping,
    Pong,
    AddDownload(AddDownloadRequest),
    Ack { ok: bool, message: Option<String> },
}

/// Encode pesan menjadi JSON satu baris (newline-delimited) untuk dikirim lewat socket IPC.
pub fn encode_line(msg: &IpcMessage) -> Result<Vec<u8>, serde_json::Error> {
    let mut bytes = serde_json::to_vec(msg)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Decode satu baris JSON dari socket IPC.
pub fn decode_line(line: &str) -> Result<IpcMessage, serde_json::Error> {
    serde_json::from_str(line.trim())
}
