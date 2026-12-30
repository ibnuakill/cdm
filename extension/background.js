const NATIVE_HOST_NAME = "com.cdm.nmhost";

function sendNative(payload) {
  return new Promise((resolve) => {
    chrome.runtime.sendNativeMessage(NATIVE_HOST_NAME, payload, (response) => {
      if (chrome.runtime.lastError) {
        resolve({
          ok: false,
          message: chrome.runtime.lastError.message,
        });
        return;
      }
      resolve(response || { ok: false, message: "Tidak ada respons dari host." });
    });
  });
}

chrome.runtime.onInstalled.addListener(() => setupContextMenus());
chrome.runtime.onStartup.addListener(() => setupContextMenus());

function setupContextMenus() {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "cdm-download-link",
      title: "Download with CDM",
      contexts: ["link"],
    });
    chrome.contextMenus.create({
      id: "cdm-download-media",
      title: "Download media with CDM",
      contexts: ["video", "audio"],
    });
  });
}

chrome.contextMenus.onClicked.addListener((info, tab) => {
  const url = String(info.linkUrl || info.srcUrl || "").trim();
  if (!url) {
    return;
  }
  sendNative({
    type: "add_download",
    url,
    filename: null,
    referrer: info.pageUrl || (tab && tab.url) || null,
    user_agent: navigator.userAgent,
  }).then((res) => {
    if (!res?.ok) {
      console.error("CDM context menu error:", res?.message);
    }
  });
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type === "check_status") {
    sendNative({ type: "ping" }).then((res) => {
      const connected = res?.type === "pong";
      sendResponse({
        connected,
        message: connected
          ? "Terhubung ke aplikasi desktop CDM"
          : res?.message || "Aplikasi CDM belum berjalan",
      });
    });
    return true;
  }

  if (message?.type === "add_download") {
    const url = String(message.url || "").trim();
    if (!url) {
      sendResponse({ ok: false, message: "URL kosong" });
      return false;
    }
    sendNative({
      type: "add_download",
      url,
      filename: message.filename || null,
      referrer: message.referrer || null,
      user_agent: navigator.userAgent,
      itag: message.itag || null,
    }).then((res) => {
      sendResponse(res?.ok ? res : { ok: false, message: res?.message || "Gagal mengirim ke CDM" });
    });
    return true;
  }
});

chrome.downloads.onCreated.addListener(async (item) => {
  const { enabled = true } = await chrome.storage.local.get("enabled");
  if (!enabled || !item.url || item.url.startsWith("blob:") || item.url.startsWith("data:")) {
    return;
  }

  try {
    await chrome.downloads.cancel(item.id);
    const response = await sendNative({
      type: "add_download",
      url: item.finalUrl || item.url,
      filename: item.filename || null,
      referrer: item.referrer || null,
      user_agent: navigator.userAgent,
    });

    if (!response.ok) {
      console.error("CDM Native Messaging error:", response.message);
    }
  } catch (err) {
    console.error("Gagal meneruskan unduhan ke CDM:", err);
  }
});
