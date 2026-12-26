const toggle = document.getElementById("toggle-enabled");
const statusBox = document.getElementById("status-box");
const refreshBtn = document.getElementById("refresh-status");

chrome.storage.local.get({ enabled: true }, ({ enabled }) => {
  toggle.checked = enabled;
});

toggle.addEventListener("change", () => {
  chrome.storage.local.set({ enabled: toggle.checked });
});

function checkConnection() {
  statusBox.textContent = "Memeriksa koneksi...";
  statusBox.className = "status-box";

  chrome.runtime.sendMessage({ type: "check_status" }, (res) => {
    if (chrome.runtime.lastError || !res) {
      statusBox.textContent = "Gagal menghubungi background extension.";
      statusBox.className = "status-box status-err";
      return;
    }

    statusBox.textContent = res.message;
    statusBox.className = res.connected ? "status-box status-ok" : "status-box status-err";
  });
}

refreshBtn.addEventListener("click", checkConnection);
checkConnection();
