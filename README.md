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
