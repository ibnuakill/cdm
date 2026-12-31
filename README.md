# Central Download Manager (CDM)

<p align="center">
  <img src="docs/screenshots/logo.png" alt="Logo Central Download Manager" width="140">
</p>

<h3 align="center">Download manager gratis untuk Windows, ditulis dengan Rust.</h3>

<p align="center">
  Multi-koneksi, resume aman, torrent, HLS/DASH, video YouTube, dan integrasi browser —
  semuanya dalam satu aplikasi desktop.
</p>

<p align="center">
  <a href="https://github.com/ibnuakill/cdm/releases/latest"><img src="https://img.shields.io/badge/Download-Windows-2a78d6?style=flat-square" alt="Download untuk Windows" height="30"></a>
  <a href="https://github.com/ibnuakill/cdm"><img src="https://img.shields.io/badge/Bahasa-Rust-orange?style=flat-square" alt="Rust" height="30"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/Lisensi-MIT-blue?style=flat-square" alt="Lisensi" height="30"></a>
</p>

<p align="center">
  <img src="docs/screenshots/main-window.png" alt="Jendela utama Central Download Manager: toolbar, sidebar kategori, dan tabel unduhan" width="880">
</p>

| 🚀 [Download](#download) | ✨ [Fitur](#fitur) | 🖼️ [Screenshot](#screenshot) | 🧩 [Ekstensi browser](#ekstensi-browser) | 🔧 [Build sendiri](#build-sendiri) |
| --- | --- | --- | --- | --- |

## Kenapa CDM?

**Tampilan yang sudah kamu kenal, tanpa biaya.**

IDM punya tempat khusus di kebiasaan banyak orang — CDM dibangun dengan pola yang sama:
toolbar berisi ikon, sidebar kategori, tabel unduhan, dan panel detail. Bedanya, CDM ditulis
dari nol dengan Rust, gratis, dan bisa dioprek.

| | CDM | IDM |
| --- | --- | --- |
| Harga | **Gratis** | Berbayar, ada masa uji coba |
| Iklan / nag screen / daftar akun | **Tidak ada** | Daftar dulu |
| Sumber terbuka | **Ya** | Tidak |
| Multi-koneksi & resume | **Ya** | Ya |
| Torrent (magnet + `.torrent`) | **Ya** | Ya |
| HLS / DASH VOD | **Ya** | Sebagian |
| Unduh video YouTube | **Ya** | Ya |
| Skrip ekstensi bisa diedit sendiri | **Ya** | Tidak |

## Fitur

- **Unduhan HTTP multi-koneksi (Range)** — satu file dipecah ke beberapa koneksi paralel,
  dengan antrean segmen dinamis (4x koneksi, work stealing).
- **Resume aman** — validasi `ETag` / `Last-Modified` (If-Range), jadi file yang berubah di
  server tidak membuat hasil unduhan rusak.
- **Retry + backoff** — otomatis mencoba ulang saat koneksi putus, tanpa mengulang dari nol.
- **Checksum otomatis** — MD5/SHA-256 dari server (Repr-Digest/Digest/x-goog-hash/Content-MD5)
  diverifikasi sebelum file di-rename.
- **Mirror URL cadangan** — per task; kalau sumber utama gagal, CDM pindah ke mirror berikutnya.
- **Aturan per-host** — User-Agent, Referer, dan jumlah koneksi sendiri per situs.
- **Proxy** — ikut setelan Windows (termasuk daftar bypass), koneksi langsung, atau proxy
  manual (HTTP/HTTPS/SOCKS) dengan daftar bypass sendiri.
- **Torrent** — magnet link, file `.torrent`, atau URL `.torrent` (engine `librqbit`).
- **HLS VOD** — master/media `.m3u8`, segmen TS/fMP4, resume per segmen.
- **DASH VOD statis** — SegmentTemplate Number/Time, SegmentTimeline, SegmentList, BaseURL,
  init + segmen fMP4/WebM. Stream live dan terenkripsi ditolak dengan pesan jelas.
- **Video YouTube** — tombol unduh di halaman YouTube, pilih kualitas (itag), resolusi di
  CDM lalu unduh langsung.
- **Tabel gaya IDM** — Source, File Name, Q, Size, Status, Time left, Transfer rate, Upload
  speed, Peers, Actions; tiap header bisa difilter (ikon funnel) dan diurutkan.
- **Sidebar kategori** — All Downloads / Unfinished / Finished, masing-masing dengan 7
  sub-kategori (Compressed, Documents, Music, Programs, Video, Torrents, Other).
- **Dialog lengkap** — Download File Info (probe URL + info server), Options, Scheduler,
  Preview, konfirmasi hapus.
- **Kenyamanan** — clipboard watcher, drag & drop, multi-select massal, rename/move, hapus ke
  recycle bin, autostart Windows.
- **Ekstensi browser** — tangkap unduhan dari Chrome/Edge/Brave, teruskan ke CDM, plus tombol
  unduh video YouTube.
- **Native messaging host menyatu** — `cdm-app.exe` merangkap host, jadi tidak ada proses
  tambahan; kalau CDM belum jalan, ekstensi menyalakannya otomatis.

## Screenshot

<p align="center">
  <img src="docs/screenshots/main-window.png" alt="Jendela utama CDM dengan enam unduhan: tiga selesai, tiga dijeda" width="880"><br>
  <sub><b>Jendela utama</b> — toolbar ikon, sidebar kategori, tabel unduhan dengan progress bar,
  filter kolom, dan status bar.</sub>
</p>

## Download

Rilis tersedia di [halaman rilis](https://github.com/ibnuakill/cdm/releases). Pilih:

| File | Kapan dipakai |
| --- | --- |
| `cdm-app.exe` | Aplikasi desktop sekaligus native messaging host. Jalankan langsung. |
| Folder `extension/` | Ekstensi browser (Manifest V3) — di-load unpacked, lihat di bawah. |

> [!NOTE]
> Build belum ditandatangani secara digital, jadi Windows SmartScreen mungkin menampilkan
> peringatan saat pertama kali dijalankan. Pilih **More info → Run anyway**.

## Ekstensi browser

Ekstensi CDM **belum ada di Chrome Web Store**, jadi dipasang dengan cara *Load unpacked*.
Tapi itu satu-satunya langkah manual: **pendaftaran native messaging host sudah otomatis.**

### Pasang ekstensi (sekali saja, ±30 detik)

1. Jalankan `cdm-app.exe` sekali. CDM otomatis menulis manifest host ke
   `%APPDATA%\cdm\com.cdm.nmhost.json` dan mendaftarkan registry key untuk Chrome, Edge,
   Brave, Vivaldi, dan Chromium.
2. Buka `chrome://extensions` (Edge: `edge://extensions`, Brave: `brave://extensions`).
3. Nyalakan **Developer mode**.
4. Klik **Load unpacked**, pilih folder `extension/` di dalam repo.
5. Klik ikon ekstensi — statusnya harus **Terhubung**.

Tidak perlu menjalankan skrip PowerShell atau mengedit registry. ID ekstensi dipaku di
`extension/manifest.json` (lewat field `key`), jadi selalu sama —
`indeoonbkjgpdedijmjfbkcakbjdmiib` — dan pendaftaran host tetap valid meskipun nanti
ekstensinya dirilis di Chrome Web Store dengan ID yang sama.

### Kalau CDM dipindah

Manifest host menyimpan path absolut `cdm-app.exe`. Kalau kamu memindahkan foldernya,
jalankan `cdm-app.exe` sekali lagi — CDM menulis ulang manifest dan registry key-nya sendiri.
Tidak ada langkah lain.

### Kalau statusnya belum "Terhubung"

- Pastikan `cdm-app.exe` pernah dijalankan minimal sekali dari lokasi sekarang.
- Buka `chrome://extensions`, klik **Reload** pada kartu ekstensi CDM.
- Cek manifest ada di `%APPDATA%\cdm\com.cdm.nmhost.json` dan path-nya menunjuk ke
  `cdm-app.exe` yang benar.
- Di Edge/Brave, pastikan ekstensi dimuat di browser yang sama dengan tempat kamu melihat
  status.

### Untuk pengembang: daftar manual

Kalau perlu mendaftarkan host untuk browser lain atau ID ekstensi lain, tersedia skrip:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/register-nmhost.ps1 -ExtensionId indeoonbkjgpdedijmjfbkcakbjdmiib
```

Skrip ini menulis `scripts/com.cdm.nmhost.generated.json` dan menambah registry key di
Chrome, Edge, dan Brave (HKCU, tanpa admin).

## Build sendiri

### Prasyarat

- Rust toolchain — <https://rustup.rs> (cek: `cargo --version`)
- Chrome, Edge, atau Brave
- Windows 10/11 (iced butuh DirectX 11, sudah tersedia di Windows modern)

### Build

```bash
git clone https://github.com/ibnuakill/cdm.git
cd cdm
git checkout develop
cargo build --release --workspace
```

Hasilnya di `target/release/`:

| File | Isi |
| --- | --- |
| `cdm-app.exe` | Aplikasi desktop + native messaging host (`--nmhost` atau argumen origin ekstensi) |

### Menjalankan

```bash
./target/release/cdm-app.exe
```

Atau saat pengembangan: `cargo run -p cdm-app`.

## Cara pakai

- **Add URL** di toolbar → tempel URL, pilih folder simpan, klik `+ Download`.
- **Add Torrent** di toolbar → tempel magnet link atau URL `.torrent`.
- **Dari browser** → klik link/file seperti biasa; unduhan dibatalkan browser dan diteruskan
  ke CDM.
- **Pause / Resume** → tombol di kolom Actions tiap baris atau toolbar.
- **Stop / Stop All** → hentikan unduhan aktif/terpilih (bisa di-resume nanti).
- **Delete / Delete Completed / Delete Missing** → hapus satu item, bersihkan yang selesai,
  atau buang entri yang filenya sudah hilang dari disk.
- **Start Queue / Stop Queue** → jalankan atau tahan antrean.
- **Options** → max concurrent, speed limit, port torrent, konfirmasi hapus, folder per
  kategori, aturan per-host, proxy.
- **Scheduler** → jadwal mulai/berhenti antrean (format `HH:MM`).
- **Preview** → lihat daftar item dan isi file torrent.
- **Sidebar** → filter per grup dan per kategori; klik chevron untuk buka-tutup sub-kategori,
  klik `×` untuk menciutkan panel.
- **Filter kolom** → klik ikon funnel di header kolom.
- **Speed Limit** → dropdown di toolbar, batasi kecepatan global.
- **Menu bar** → Tasks / File / Downloads / View / Help.

## Data yang disimpan

Semua state ada di `%APPDATA%\cdm\`:

| File | Isi |
| --- | --- |
| `tasks.json` | Daftar unduhan + progres (bisa dilanjutkan setelah app ditutup) |
| `config.json` | Folder simpan terakhir, autostart, max concurrent, aturan per-host, proxy, dll. |
| `torrents/` | State session torrent |
| `com.cdm.nmhost.json` | Manifest native messaging host (ditulis otomatis) |

## Struktur proyek

```
crates/
  cdm-ipc/    Tipe pesan & protokol IPC bersama (extension ↔ host ↔ app)
  cdm-core/   Engine unduhan: HTTP Range, multi-part, resume, HLS, DASH, torrent, proxy, probe
  cdm-app/    GUI iced + mode native messaging host (satu binary cdm-app.exe)
extension/    Ekstensi browser Manifest V3 (background, content, popup, tombol YouTube)
scripts/      Skrip bantu (register-nmhost.ps1, make-icon.py)
docs/         Screenshot dan dokumen
```

## Lisensi

Lihat [LICENSE](LICENSE).
