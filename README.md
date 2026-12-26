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

## Install dari Awal (Windows)

### 1. Prasyarat

- Rust toolchain: https://rustup.rs (cek: `cargo --version`)
- Chrome, Edge, atau Brave
- Windows 10/11 (butuh DirectX 11 untuk render iced; sudah ada di Windows modern)

### 2. Ambil kode & build

```bash
git clone https://github.com/ibnuakill/cdm.git
cd cdm
git checkout develop
cargo build --release --workspace
```

Hasil build ada di `target/release/`:
- `cdm-app.exe` — aplikasi desktop
- `cdm-nmhost.exe` — jembatan ke browser

### 3. Daftarkan native messaging host (sekali saja)

```powershell
powershell -ExecutionPolicy Bypass -File scripts/register-nmhost.ps1 -ExtensionId indeoonbkjgpdedijmjfbkcakbjdmiib
```

Ini menulis manifest `scripts/com.cdm.nmhost.generated.json` dan menambah registry key di Chrome, Edge, dan Brave (HKCU, tidak butuh admin).

### 4. Pasang ekstensi

1. Buka `chrome://extensions` (Edge: `edge://extensions`, Brave: `brave://extensions`)
2. Aktifkan **Developer mode** (pojok kanan atas)
3. Klik **Load unpacked**, pilih folder `extension/` di dalam repo
4. Pastikan ID ekstensi yang muncul = `indeoonbkjgpdedijmjfbkcakbjdmiib`

### 5. Jalankan

```bash
./target/release/cdm-app.exe
```

Lalu klik ikon ekstensi di browser → status harus "Terhubung ke aplikasi desktop CDM".

## Cara Pakai

- **Add URL** di toolbar → tempel URL, pilih folder simpan, klik `+ Download`.
- **Dari browser**: klik link/file seperti biasa, unduhan dibatalkan browser dan diteruskan ke CDM.
- **Pause / Resume**: tombol di kolom Actions tiap baris (ikon pause/play) atau toolbar.
- **Stop All**: hentikan semua unduhan aktif (bisa di-resume nanti).
- **Delete / Del Completed**: hapus satu item atau bersihkan yang sudah selesai.
- **Sidebar**: filter per kategori (Compressed/Documents/Music/Programs/Video) atau per status (Unfinished/Finished/Queues).
- **Speed Limit**: dropdown di toolbar, batasi kecepatan global.
- **Menu bar**: Tasks / File / Downloads / View / Help — dropdown aksi + About.

Folder simpan terakhir disimpan di `config.json` (satu folder dengan `tasks.json`, di `%APPDATA%\cdm\`) dan dipakai lagi saat app dibuka.

Progres disimpan di `tasks.json` (lokasi default via `cdm_core::store::default_state_path`), jadi unduhan bisa dilanjutkan setelah app ditutup dan dibuka lagi.

Catatan: jalankan ulang langkah 3 kalau `cdm-nmhost.exe` dipindahkan (path absolut tercatat di manifest).
