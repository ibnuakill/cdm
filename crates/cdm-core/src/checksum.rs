use crate::error::DownloadError;
use sha2::Digest;
use std::io::Read;

/// Algoritma checksum yang dikenali.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksumAlgo {
    Md5,
    Sha256,
}

/// Parse spesifikasi checksum tersimpan: `sha256:<hex>`, `md5:<hex>`, atau
/// hex polos (panjang 64 = SHA-256, 32 = MD5).
pub fn parse_expected(spec: &str) -> Option<(ChecksumAlgo, String)> {
    let s = spec.trim();
    let lower = s.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("sha256:") {
        let rest = rest.trim();
        if rest.len() == 64 && rest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some((ChecksumAlgo::Sha256, rest.to_string()));
        }
    }
    if let Some(rest) = lower.strip_prefix("md5:") {
        let rest = rest.trim();
        if rest.len() == 32 && rest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some((ChecksumAlgo::Md5, rest.to_string()));
        }
    }
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some((ChecksumAlgo::Sha256, lower));
    }
    if s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some((ChecksumAlgo::Md5, lower));
    }
    None
}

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

/// Hash MD5 sebuah file (hex huruf kecil), streaming per 64 KiB.
pub async fn md5_file(path: &std::path::Path) -> Result<String, DownloadError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<String, DownloadError> {
        let mut f = std::fs::File::open(&path)?;
        let mut hasher = Md5::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hex_lower(&hasher.finalize()))
    })
    .await
    .map_err(|e| DownloadError::Io(std::io::Error::other(e)))?
}

pub fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

// ─── MD5 (RFC 1321) murni Rust supaya tidak menambah dependency ──────────────

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

struct Md5 {
    a: u32,
    b: u32,
    c: u32,
    d: u32,
    len: u64,
    buf: Vec<u8>,
}

impl Md5 {
    fn new() -> Self {
        Self {
            a: 0x67452301,
            b: 0xefcdab89,
            c: 0x98badcfe,
            d: 0x10325476,
            len: 0,
            buf: Vec::new(),
        }
    }

    fn update(&mut self, data: &[u8]) {
        self.len += data.len() as u64;
        self.buf.extend_from_slice(data);
        let mut offset = 0;
        while self.buf.len() - offset >= 64 {
            let block: [u8; 64] = self.buf[offset..offset + 64].try_into().unwrap();
            self.process(&block);
            offset += 64;
        }
        if offset > 0 {
            self.buf.drain(..offset);
        }
    }

    fn finalize(mut self) -> [u8; 16] {
        let bit_len = self.len.wrapping_mul(8);
        let mut pad = vec![0x80u8];
        while (self.len as usize + pad.len()) % 64 != 56 {
            pad.push(0);
        }
        pad.extend_from_slice(&bit_len.to_le_bytes());
        self.update(&pad);
        // Semua blok sudah diproses; buf kosong setelah update.
        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&self.a.to_le_bytes());
        out[4..8].copy_from_slice(&self.b.to_le_bytes());
        out[8..12].copy_from_slice(&self.c.to_le_bytes());
        out[12..16].copy_from_slice(&self.d.to_le_bytes());
        out
    }

    fn process(&mut self, block: &[u8; 64]) {
        let mut m = [0u32; 16];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            m[i] = u32::from_le_bytes(chunk.try_into().unwrap());
        }
        let (mut a, mut b, mut c, mut d) = (self.a, self.b, self.c, self.d);
        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | (!b & d), i)
            } else if i < 32 {
                ((d & b) | (!d & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | !d), (7 * i) % 16)
            };
            let tmp = d;
            d = c;
            c = b;
            let sum = a
                .wrapping_add(f)
                .wrapping_add(MD5_K[i])
                .wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(MD5_S[i]));
            a = tmp;
        }
        self.a = self.a.wrapping_add(a);
        self.b = self.b.wrapping_add(b);
        self.c = self.c.wrapping_add(c);
        self.d = self.d.wrapping_add(d);
    }
}

/// MD5 dari slice byte (hex huruf kecil). Dipakai test & parsing Content-MD5.
pub fn md5_hex(data: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(data);
    hex_lower(&h.finalize())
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

    #[test]
    fn md5_known_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[tokio::test]
    async fn md5_file_matches_slice() {
        let path = std::env::temp_dir().join(format!("cdm_md5_{}.bin", std::process::id()));
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let hash = md5_file(&path).await.unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(hash, md5_hex(&data));
    }

    #[test]
    fn parses_expected_formats() {
        let sha = "a".repeat(64);
        let md5 = "b".repeat(32);
        assert_eq!(parse_expected(&sha), Some((ChecksumAlgo::Sha256, sha.clone())));
        assert_eq!(
            parse_expected(&format!("SHA256:{}", sha.to_uppercase())),
            Some((ChecksumAlgo::Sha256, sha))
        );
        assert_eq!(parse_expected(&md5), Some((ChecksumAlgo::Md5, md5.clone())));
        assert_eq!(parse_expected(&format!("md5:{md5}")), Some((ChecksumAlgo::Md5, md5)));
        assert_eq!(parse_expected("nope"), None);
    }
}
