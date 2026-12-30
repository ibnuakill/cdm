use crate::error::DownloadError;
use sha2::Digest;
use std::io::Read;

/// Hash SHA-256 sebuah file (hex huruf kecil). Dipakai verifikasi checksum final.
pub async fn sha256_file(path: &std::path::Path) -> Result<String, DownloadError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<String, DownloadError> {
        let mut f = std::fs::File::open(&path)?;
        let mut hasher = sha2::Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(format!("{:x}", hasher.finalize()))
    })
    .await
    .map_err(|e| DownloadError::Io(std::io::Error::other(e)))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sha256_of_known_input() {
        let path = std::env::temp_dir().join("cdm_sha256_test.txt");
        std::fs::write(&path, b"abc").unwrap();
        let hash = sha256_file(&path).await.unwrap();
        let _ = std::fs::remove_file(&path);
        // sha256("abc") = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
        assert_eq!(hash, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
