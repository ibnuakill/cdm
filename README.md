# Central Download Manager (CDM)

Download manager dengan **Rust + Iced** dan **Browser Extension** (Manifest V3).

## Struktur Proyek

- `crates/cdm-ipc` — Tipe pesan & protokol IPC bersama antara extension, native messaging host, dan app.
- `crates/cdm-core` — Core download engine (HTTP Range, multi-part, resume, progress events).
- `crates/cdm-app` — Desktop GUI berbasis `iced`.
- `crates/cdm-nmhost` — Native Messaging Host untuk integrasi browser extension.
- `extension/` — Browser extension (Manifest V3).

## Menjalankan

Pastikan Rust toolchain (`rustup`, `cargo`) sudah terpasang:

```bash
cargo run -p cdm-app
```

## Memasang Ekstensi Browser (Chrome / Edge)

1. Build native messaging host:

```bash
cargo build --release -p cdm-nmhost
```

2. Daftarkan host (ID ekstensi sudah dipatok di `extension/manifest.json` lewat field `key`):

```powershell
powershell -ExecutionPolicy Bypass -File scripts/register-nmhost.ps1 -ExtensionId indeoonbkjgpdedijmjfbkcakbjdmiib
```

3. Buka `chrome://extensions` (atau `edge://extensions`), aktifkan **Developer mode**, klik **Load unpacked**, pilih folder `extension/`.

4. Jalankan aplikasi desktop (`target/release/cdm-app.exe`), lalu klik ikon ekstensi untuk cek status koneksi.

Semua unduhan browser akan dibatalkan dan dialihkan ke CDM.

Catatan: jalankan ulang langkah 2 kalau `cdm-nmhost.exe` dipindahkan (path absolut tercatat di manifest).
