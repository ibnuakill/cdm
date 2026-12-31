# Listing Microsoft Edge Add-ons — Central Download Manager

Teks siap tempel untuk Partner Center (Edge Add-ons). Bahasa listing: `en-US` (wajib) + `id-ID`.

## Data singkat

| Field | Nilai |
| --- | --- |
| Nama | Central Download Manager |
| Versi | 0.2.1 (dari `extension/manifest.json`) |
| Paket | `extension-upload.zip` (manifest.json di root zip) |
| Kategori | Productivity |
| Logo | `docs/screenshots/logo-300.png` (300x300) |
| Screenshot | `docs/screenshots/store-1280x800.png` (1280x800) |
| Website | https://github.com/ibnuakill/cdm |
| Support | https://github.com/ibnuakill/cdm/issues |
| Privacy policy | https://github.com/ibnuakill/cdm/blob/develop/PRIVACY.md |

## Deskripsi (en-US, min 250 karakter)

Central Download Manager (CDM) connects your browser to the CDM desktop app, a free
multi-connection download manager for Windows. Instead of letting the browser handle a
download, the extension cancels it and hands the link to CDM, which splits the file across
several connections, resumes safely after a drop, retries on failure, and verifies the
server's checksum.

On YouTube pages the extension adds a Download button next to the video so you can pick a
quality and send it straight to CDM. The toolbar popup shows whether the desktop app is
connected and lets you pause or resume the capture of browser downloads.

The extension is a bridge: it needs the free CDM desktop app for Windows to be installed
and running once before it can transfer a download. Installing the app also registers the
native messaging host automatically, so there is no extra setup step.

Features:
- Catch downloads from the browser and send them to CDM
- Download button on YouTube with quality selection
- Right-click menu to send a link or media to CDM
- Popup showing connection status and quick toggles

CDM desktop app: https://github.com/ibnuakill/cdm

## Deskripsi (id-ID, min 250 karakter)

Central Download Manager (CDM) menghubungkan browser kamu dengan aplikasi desktop CDM,
download manager gratis multi-koneksi untuk Windows. Alih-alih membiarkan browser mengunduh
file, ekstensi membatalkan unduhan lalu meneruskan tautannya ke CDM. CDM memecah file ke
beberapa koneksi, melanjutkan unduhan dengan aman setelah koneksi putus, mencoba ulang saat
gagal, dan memverifikasi checksum dari server.

Di halaman YouTube, ekstensi menambahkan tombol Download di samping video supaya kamu bisa
memilih kualitas lalu mengirimnya langsung ke CDM. Popup toolbar menunjukkan status koneksi
ke aplikasi desktop dan tombol cepat untuk menjeda atau melanjutkan penangkapan unduhan.

Ekstensi ini butuh aplikasi desktop CDM gratis untuk Windows, yang harus dipasang dan
dijalankan sekali sebelum bisa memindahkan unduhan. Menjalankan aplikasinya sekaligus
mendaftarkan native messaging host secara otomatis, jadi tidak ada langkah tambahan.

Fitur:
- Tangkap unduhan browser dan kirim ke CDM
- Tombol Download di YouTube dengan pilihan kualitas
- Menu klik kanan untuk mengirim tautan atau media ke CDM
- Popup berisi status koneksi dan tombol cepat

Aplikasi desktop CDM: https://github.com/ibnuakill/cdm

## Justifikasi permission

- `downloads` — dipakai untuk membatalkan unduhan yang sedang dibuat browser agar CDM bisa
  mengambil alih, dan untuk membaca nama file/URL unduhan yang sedang berjalan.
- `nativeMessaging` — kanal utama ke aplikasi desktop CDM (`com.cdm.nmhost`); tanpa ini
  ekstensi tidak bisa mengirim unduhan ke CDM.
- `contextMenus` — menambah item "Download with CDM" di menu klik kanan untuk tautan dan media.
- `storage` — menyimpan preferensi kecil (toggle aktif/nonaktif, status terakhir) secara lokal
  di browser.
- Host permission `<all_urls>` — content script hanya dipasang untuk mendeteksi tautan/file
  yang diklik dan tombol Download di YouTube; tidak ada data halaman yang dikirim ke server
  mana pun. Semua data hanya dikirim ke aplikasi CDM di komputer yang sama lewat native
  messaging.

## Remote code

Tidak. Semua kode ada di dalam paket ekstensi. Tidak ada `eval`, `new Function`, atau skrip
yang diambil dari URL luar.

## Data usage

- Tidak mengumpulkan data pribadi.
- Tidak menjual atau mentransfer data ke pihak ketiga.
- Tidak memakai data untuk menentukan kelayakan kredit.
- Tidak memakai data untuk tujuan yang tidak berkaitan dengan fungsi ekstensi.
- Data hanya berpindah secara lokal: browser → aplikasi CDM di komputer yang sama.

## Notes for certification (tempel di Submit)

This extension is a bridge to a separate desktop app for Windows, Central Download Manager
(CDM). It cannot function on its own.

How to test:
1. Download the Windows app from https://github.com/ibnuakill/cdm/releases (or build from
   source with `cargo build --release --workspace`).
2. Run `cdm-app.exe` once. It writes the native messaging host manifest to
   `%APPDATA%\cdm\com.cdm.nmhost.json` and registers the host for Edge under
   `HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.cdm.nmhost`. The extension ID is
   fixed by the `key` field in manifest.json.
3. Click the extension icon in Edge. The popup should say "Terhubung" (connected).
4. Right-click any file link → "Download with CDM" to send it to the app. The app opens its
   Download File Info dialog for that URL.
5. On a YouTube watch page, a Download button appears next to the video.

Notes:
- The extension sends messages only to the local desktop app over native messaging; no
  network requests are made by the extension itself.
- Content scripts only add the YouTube button and the link/file interception; they do not
  collect page content.
- Edge Add-ons may assign an extension ID that differs from the `key`-derived ID. The desktop
  app accepts extra IDs from `extension_ids` in `config.json`; add the published Edge ID
  there (or re-run the app) and the host manifest lists it in `allowed_origins`.

## Setelah terbit di Edge Add-ons (WAJIB, sekali)

Edge memberi **ID ekstensi sendiri** untuk paket yang sama — `key` di manifest tidak
menyamakannya dengan ID Chrome. Tanpa ini, popup akan bilang belum terhubung.

1. Buka Partner Center → Extension overview → salin **Extension ID** Edge (32 huruf).
2. Tambahkan ke `config.json` di `%APPDATA%\cdm\config.json`:

```json
{
  "extension_ids": ["<EDGE_EXTENSION_ID>"]
}
```

3. Jalankan `cdm-app.exe` sekali. Manifest host ditulis ulang dengan dua origin:
   `chrome-extension://indeoonbkjgpdedijmjfbkcakbjdmiib/` (dari `key`, untuk unpacked/CWS)
   dan `chrome-extension://<EDGE_EXTENSION_ID>/`.
4. Muat ulang ekstensi di `edge://extensions` → status jadi **Terhubung**.

Kalau nanti rilis juga di Chrome Web Store, ID-nya tetap `indeoonbkjgpdedijmjfbkcakbjdmiib`
(berkat `key`), jadi tidak perlu entri tambahan.

## Urutan klik di Partner Center

1. https://partner.microsoft.com/dashboard → Workspaces → **Edge**.
2. **Create new extension** → upload `extension-upload.zip`.
3. **Availability** → Public, all markets → Save & Continue.
4. **Properties** → Category Productivity, Website + Support URL → Save & Continue.
5. **Privacy** → isi Single Purpose, Permission justification, Remote code = No, Data usage,
   Privacy policy URL → Save & Continue.
6. **Store listings** → Edit details `en-US` (dan `id-ID`) → nama, deskripsi, logo 300x300,
   screenshot 1280x800, short description → Save draft.
7. **Publish** → tempel Notes for certification → Publish.
8. Tunggu sertifikasi (hingga 7 hari kerja). Status berubah jadi **In the Store**.
