# Central Download Manager (CDM)

Download manager dengan **Rust + Iced** dan **Browser Extension** (Manifest V3).

## Struktur Proyek

- `crates/cdm-ipc` — Tipe pesan & protokol IPC bersama antara extension, native messaging host, dan app.
- `crates/cdm-core` — Core download engine (HTTP Range, multi-part, resume, progress events) + engine torrent (`librqbit`).
- `crates/cdm-app` — Desktop GUI berbasis `iced`.
- `crates/cdm-nmhost` — Native Messaging Host untuk integrasi browser extension.
- `extension/` — Browser extension (Manifest V3).

## Fitur

- Unduhan HTTP multi-koneksi (Range), resume, antrean, batas kecepatan.
- Torrent: magnet link, file `.torrent`, atau URL `.torrent` (via `librqbit`).
- Autostart: CDM terdaftar di `HKCU\...\Run` dan otomatis jalan saat login Windows.
- Kalau CDM belum jalan, `cdm-nmhost` menyalakannya otomatis saat ekstensi mengirim unduhan.
- Tabel gaya IDM: Source, File Name, Q, Size, Status, Time left, Transfer rate, Upload speed, Peers, Actions — tiap header punya filter (ikon funnel).
- Sidebar tree: All Downloads / Unfinished / Finished, masing-masing dengan 7 sub-kategori (Compressed, Documents, Music, Programs, Video, Torrents, Other). Chevron grup bisa dibuka-tutup.
- Dialog: Download File Info (probe URL), Options, Scheduler, Preview, konfirmasi hapus.
- Konfirmasi sebelum hapus file di disk.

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

Lalu klik ikon ekstensi di browser → status harus "Terhubung".

## Cara Pakai

- **Add URL** di toolbar → tempel URL, pilih folder simpan, klik `+ Download`.
- **Add Torrent** di toolbar → tempel magnet link atau URL `.torrent`.
- **Dari browser**: klik link/file seperti biasa, unduhan dibatalkan browser dan diteruskan ke CDM.
- **Pause / Resume**: tombol di kolom Actions tiap baris (ikon pause/play) atau toolbar.
- **Stop / Stop All**: hentikan unduhan aktif/terpilih (bisa di-resume nanti).
- **Delete / Delete Completed / Delete Missing**: hapus satu item, bersihkan yang selesai, atau buang entri yang filenya sudah hilang dari disk.
- **Start Queue / Stop Queue**: jalankan atau tahan antrean.
- **Options**: max concurrent, speed limit, port torrent, konfirmasi hapus, folder per kategori.
- **Scheduler**: jadwal mulai/berhenti antrean (format `HH:MM`).
- **Preview**: lihat daftar item dan isi file torrent.
- **Sidebar**: filter per grup (All Downloads / Unfinished / Finished) dan per kategori (Compressed/Documents/Music/Programs/Video/Torrents/Other). Klik chevron untuk buka-tutup sub-kategori, klik `×` untuk menciutkan panel jadi satu baris All Downloads.
- **Filter kolom**: klik ikon funnel di header kolom untuk memfilter baris.
- **Speed Limit**: dropdown di toolbar, batasi kecepatan global.
- **Menu bar**: Tasks / File / Downloads / View / Help — dropdown aksi + About.

Folder simpan terakhir disimpan di `config.json` (satu folder dengan `tasks.json`, di `%APPDATA%\cdm\`) dan dipakai lagi saat app dibuka. Config juga menyimpan `autostart`, `max_concurrent`, `torrent_port`, dan `category_dirs`.

Progres disimpan di `tasks.json` (lokasi default via `cdm_core::store::default_state_path`), jadi unduhan bisa dilanjutkan setelah app ditutup dan dibuka lagi. State session torrent ada di `%APPDATA%\cdm\torrents\`.

Catatan: jalankan ulang langkah 3 kalau `cdm-nmhost.exe` dipindahkan (path absolut tercatat di manifest).
