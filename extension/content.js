/* Content script CDM:
   - Tombol mengambang "Download video" di halaman YouTube (ala IDM).
   - Chip "Download with CDM" saat hover tautan file di halaman mana pun.
   Keduanya mengirim permintaan ke background -> native host -> aplikasi CDM. */
(() => {
  if (window.top !== window) return;

  const FILE_RE = /\.(zip|rar|7z|tar|gz|tgz|bz2|xz|exe|msi|dmg|pkg|deb|rpm|apk|ipa|iso|img|pdf|epub|mobi|doc|docx|xls|xlsx|ppt|pptx|csv|mp3|m4a|flac|wav|ogg|aac|opus|mp4|mkv|webm|avi|mov|flv|wmv|m4v|ts|jpg|jpeg|png|gif|webp|svg|bmp|bin|torrent|srt|vtt)(\?|#|$)/i;

  let settings = { enabled: true, overlay: true };

  // ── util ────────────────────────────────────────────────────────────────
  function fmtSize(bytes) {
    if (!bytes) return "";
    const units = ["B", "KB", "MB", "GB", "TB"];
    let n = bytes;
    let i = 0;
    while (n >= 1024 && i < units.length - 1) {
      n /= 1024;
      i += 1;
    }
    return `${n >= 100 ? Math.round(n) : n.toFixed(n >= 10 ? 1 : 2)} ${units[i]}`;
  }

  function toast(text) {
    let el = document.getElementById("cdm-toast");
    if (!el) {
      el = document.createElement("div");
      el.id = "cdm-toast";
      document.documentElement.appendChild(el);
    }
    el.textContent = text;
    el.classList.add("cdm-show");
    clearTimeout(el._t);
    el._t = setTimeout(() => el.classList.remove("cdm-show"), 2200);
  }

  function send(msg) {
    return new Promise((resolve) => {
      chrome.runtime.sendMessage(msg, (res) => {
        if (chrome.runtime.lastError) {
          resolve({ ok: false, message: chrome.runtime.lastError.message });
          return;
        }
        resolve(res || { ok: false, message: "Tidak ada respons" });
      });
    });
  }

  async function requestDownload(payload) {
    const res = await send({ type: "add_download", ...payload });
    if (res && res.ok) {
      toast("Ditambahkan ke CDM");
    } else {
      toast(`CDM: ${(res && res.message) || "gagal menambah unduhan"}`);
    }
    return res;
  }

  // ── YouTube floating bar ────────────────────────────────────────────────
  const yt = {
    bar: null,
    menu: null,
    videoId: null,
    title: "",
    formats: [],
    closedFor: null,
    pos: null,
  };

  function isYouTube() {
    return /(^|\.)youtube\.com$/.test(location.hostname) || location.hostname === "youtu.be";
  }

  function buildBar() {
    if (yt.bar) return;
    const bar = document.createElement("div");
    bar.id = "cdm-float";
    bar.className = "cdm-hidden";
    bar.innerHTML = `
      <span class="cdm-grip" title="Drag the dots to move it to another corner, or outside the video">
        <i></i><i></i><i></i><i></i><i></i><i></i>
      </span>
      <span class="cdm-logo" aria-hidden="true">
        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M12 3v12"/><polyline points="7 11 12 16 17 11"/><path d="M5 20h14"/>
        </svg>
      </span>
      <button class="cdm-main" type="button">Download video</button>
      <button class="cdm-caret" type="button" title="Pilih kualitas">▾</button>
      <button class="cdm-close" type="button" title="Tutup">×</button>`;
    document.documentElement.appendChild(bar);

    const menu = document.createElement("div");
    menu.id = "cdm-float-menu";
    document.documentElement.appendChild(menu);

    yt.bar = bar;
    yt.menu = menu;

    bar.querySelector(".cdm-main").addEventListener("click", () => {
      const best = pickBest();
      if (!best) return;
      downloadYt(best);
    });
    bar.querySelector(".cdm-caret").addEventListener("click", (e) => {
      e.stopPropagation();
      toggleMenu();
    });
    bar.querySelector(".cdm-close").addEventListener("click", () => {
      yt.closedFor = yt.videoId;
      bar.classList.add("cdm-hidden");
      menu.classList.remove("cdm-open");
    });

    // Tooltip sederhana lewat title (grip sudah punya title).
    bar.querySelector(".cdm-main").title = "Download the best quality";

    makeDraggable(bar);

    document.addEventListener("click", (e) => {
      if (!menu.contains(e.target)) menu.classList.remove("cdm-open");
    });
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") menu.classList.remove("cdm-open");
    });
  }

  function pickBest() {
    const muxed = yt.formats.filter((f) => f.muxed).sort((a, b) => (b.size || 0) - (a.size || 0));
    return muxed[0] || null;
  }

  function toggleMenu() {
    const menu = yt.menu;
    if (!menu) return;
    if (menu.classList.contains("cdm-open")) {
      menu.classList.remove("cdm-open");
      return;
    }
    const muxed = yt.formats.filter((f) => f.muxed).sort((a, b) => (b.size || 0) - (a.size || 0));
    const rows = muxed.length ? muxed : [];
    menu.innerHTML = "";
    if (!rows.length) {
      const empty = document.createElement("button");
      empty.type = "button";
      empty.textContent = "Belum ada format siap unduh";
      empty.disabled = true;
      menu.appendChild(empty);
    }
    for (const f of rows) {
      const b = document.createElement("button");
      b.type = "button";
      const label = document.createElement("span");
      label.textContent = f.label || `${f.itag}`;
      const meta = document.createElement("span");
      meta.className = "cdm-meta";
      meta.textContent = [fmtSize(f.size), f.mime.includes("mp4") ? "MP4" : f.mime.includes("webm") ? "WebM" : ""]
        .filter(Boolean)
        .join(" · ");
      b.appendChild(label);
      b.appendChild(meta);
      b.addEventListener("click", () => {
        menu.classList.remove("cdm-open");
        downloadYt(f);
      });
      menu.appendChild(b);
    }
    const r = yt.bar.getBoundingClientRect();
    menu.style.left = `${Math.max(8, Math.min(r.left, window.innerWidth - 230))}px`;
    menu.style.top = `${Math.min(r.bottom + 6, window.innerHeight - 290)}px`;
    menu.classList.add("cdm-open");
  }

  function downloadYt(f) {
    if (!yt.videoId) return;
    requestDownload({
      url: `https://www.youtube.com/watch?v=${yt.videoId}`,
      itag: f.itag,
      filename: yt.title ? `${yt.title}.mp4` : null,
      referrer: location.href,
    });
  }

  function makeDraggable(bar) {
    const grip = bar.querySelector(".cdm-grip");
    let start = null;
    grip.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      grip.setPointerCapture(e.pointerId);
      const r = bar.getBoundingClientRect();
      start = { x: e.clientX - r.left, y: e.clientY - r.top };
    });
    grip.addEventListener("pointermove", (e) => {
      if (!start) return;
      const left = Math.max(4, Math.min(e.clientX - start.x, window.innerWidth - bar.offsetWidth - 4));
      const top = Math.max(4, Math.min(e.clientY - start.y, window.innerHeight - bar.offsetHeight - 4));
      bar.style.left = `${left}px`;
      bar.style.top = `${top}px`;
      yt.pos = { left, top };
    });
    const end = () => {
      if (!start) return;
      start = null;
      if (yt.pos) chrome.storage.local.set({ cdmBarPos: yt.pos });
    };
    grip.addEventListener("pointerup", end);
    grip.addEventListener("pointercancel", end);
  }

  function placeBar() {
    const bar = yt.bar;
    if (!bar) return;
    if (yt.pos) {
      bar.style.left = `${Math.min(yt.pos.left, window.innerWidth - bar.offsetWidth - 4)}px`;
      bar.style.top = `${Math.min(yt.pos.top, window.innerHeight - bar.offsetHeight - 4)}px`;
      return;
    }
    const video =
      document.querySelector("#movie_player video") ||
      document.querySelector("video.html5-main-video") ||
      document.querySelector("video");
    if (!video) {
      bar.style.left = "16px";
      bar.style.top = "16px";
      return;
    }
    const r = video.getBoundingClientRect();
    const left = Math.max(8, r.left + 12);
    const top = Math.max(8, r.bottom - bar.offsetHeight - 12);
    bar.style.left = `${left}px`;
    bar.style.top = `${top}px`;
  }

  function showBar() {
    if (!settings.enabled || !settings.overlay) return;
    if (!isYouTube() || !yt.videoId || !yt.formats.length) return;
    if (yt.closedFor === yt.videoId) return;
    buildBar();
    yt.bar.classList.remove("cdm-hidden");
    placeBar();
  }

  function hideBar() {
    if (yt.bar) yt.bar.classList.add("cdm-hidden");
    if (yt.menu) yt.menu.classList.remove("cdm-open");
  }

  // yt.js (MAIN world) mengirim format lewat window.postMessage.
  window.addEventListener("message", (e) => {
    if (e.source !== window || !e.data || e.data.source !== "cdm-yt") return;
    if (e.data.kind === "formats") {
      yt.videoId = e.data.videoId;
      yt.title = e.data.title || "";
      yt.formats = Array.isArray(e.data.formats) ? e.data.formats : [];
      if (yt.closedFor && yt.closedFor !== yt.videoId) yt.closedFor = null;
      showBar();
    }
  });

  let lastHref = location.href;
  setInterval(() => {
    if (location.href !== lastHref) {
      lastHref = location.href;
      hideBar();
      yt.videoId = null;
      yt.formats = [];
      setTimeout(() => window.postMessage({ source: "cdm-yt", kind: "req" }, "*"), 900);
    }
  }, 800);

  function nudgeYt() {
    if (!isYouTube()) return;
    window.postMessage({ source: "cdm-yt", kind: "req" }, "*");
  }
  nudgeYt();
  document.addEventListener("yt-navigate-finish", () => setTimeout(nudgeYt, 900));
  window.addEventListener("resize", () => {
    if (yt.bar && !yt.bar.classList.contains("cdm-hidden")) placeBar();
  });

  // ── Chip tautan file (semua halaman) ────────────────────────────────────
  let chip = null;
  let chipHref = null;
  let hoverTimer = null;

  function hideChip() {
    if (chip) chip.remove();
    chip = null;
    chipHref = null;
  }

  function showChip(anchor) {
    const href = anchor.href;
    if (!href || href.startsWith("javascript:") || href.startsWith("blob:")) return;
    if (chip && chipHref === href) return;
    hideChip();
    const url = new URL(href, location.href);
    const name = decodeURIComponent(url.pathname.split("/").pop() || "download");
    chip = document.createElement("button");
    chip.id = "cdm-link-chip";
    chip.type = "button";
    chip.textContent = "Download with CDM";
    chip.title = name;
    const r = anchor.getBoundingClientRect();
    chip.style.left = `${Math.max(4, r.left + window.scrollX)}px`;
    chip.style.top = `${Math.max(4, r.bottom + window.scrollY + 4)}px`;
    chip.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      requestDownload({ url: href, filename: name, referrer: location.href });
      hideChip();
    });
    chip.addEventListener("mouseleave", () => hideChip());
    document.documentElement.appendChild(chip);
    chipHref = href;
  }

  function linkCandidate(node) {
    const a = node && node.closest ? node.closest("a[href]") : null;
    if (!a) return null;
    if (a.hasAttribute("download")) return a;
    if (FILE_RE.test(a.getAttribute("href") || "")) return a;
    if (a.href && FILE_RE.test(a.href)) return a;
    return null;
  }

  document.addEventListener(
    "mouseover",
    (e) => {
      if (!settings.enabled) return;
      if (e.target && e.target.id === "cdm-link-chip") return;
      const a = linkCandidate(e.target);
      clearTimeout(hoverTimer);
      if (!a) {
        hideChip();
        return;
      }
      hoverTimer = setTimeout(() => {
        if (a.isConnected) showChip(a);
      }, 450);
    },
    true
  );

  document.addEventListener(
    "mouseout",
    (e) => {
      if (e.target && e.target.id === "cdm-link-chip") return;
      clearTimeout(hoverTimer);
    },
    true
  );

  // Muat pengaturan & posisi bar.
  chrome.storage.local.get({ enabled: true, overlay: true, cdmBarPos: null }, (v) => {
    settings = { enabled: v.enabled !== false, overlay: v.overlay !== false };
    if (v.cdmBarPos) yt.pos = v.cdmBarPos;
    if (!settings.enabled) hideChip();
    else nudgeYt();
  });
  chrome.storage.onChanged.addListener((changes, area) => {
    if (area !== "local") return;
    if (changes.enabled) settings.enabled = changes.enabled.newValue !== false;
    if (changes.overlay) {
      settings.overlay = changes.overlay.newValue !== false;
      if (!settings.overlay) hideBar();
      else nudgeYt();
    }
    if (!settings.enabled) {
      hideChip();
      hideBar();
    }
  });
})();
