const toggle = document.getElementById("toggle-enabled");
const toggleOverlay = document.getElementById("toggle-overlay");
const statusCard = document.getElementById("status-card");
const statusTitle = document.getElementById("status-title");
const statusDesc = document.getElementById("status-desc");
const refreshBtn = document.getElementById("refresh-status");
const refreshIcon = document.getElementById("refresh-icon");

chrome.storage.local.get({ enabled: true, overlay: true }, ({ enabled, overlay }) => {
  toggle.checked = enabled;
  toggleOverlay.checked = overlay;
});

toggle.addEventListener("change", () => {
  chrome.storage.local.set({ enabled: toggle.checked });
});

toggleOverlay.addEventListener("change", () => {
  chrome.storage.local.set({ overlay: toggleOverlay.checked });
});

function setStatus(kind, title, desc) {
  statusCard.className = `status-card ${kind}`;
  statusTitle.textContent = title;
  statusDesc.textContent = desc;
}

function checkConnection() {
  refreshBtn.disabled = true;
  refreshIcon.classList.add("spinning");
  setStatus("busy", "Memeriksa koneksi...", "Menghubungkan ke aplikasi desktop");

  chrome.runtime.sendMessage({ type: "check_status" }, (res) => {
    refreshBtn.disabled = false;
    refreshIcon.classList.remove("spinning");

    if (chrome.runtime.lastError || !res) {
      setStatus("err", "Gagal terhubung", "Background extension tidak merespons");
      return;
    }

    if (res.connected) {
      setStatus("ok", "Terhubung", res.message || "Aplikasi CDM siap menerima unduhan");
    } else {
      setStatus("err", "Belum terhubung", res.message || "Aplikasi CDM belum berjalan");
    }
  });
}

refreshBtn.addEventListener("click", checkConnection);
checkConnection();
