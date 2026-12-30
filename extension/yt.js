// Jembatan halaman YouTube: baca `ytInitialPlayerResponse` (hanya bisa dari
// world MAIN) lalu kirim daftar format ke content script isolated.
(() => {
  let lastVideoId = null;

  function collect() {
    const pr = window.ytInitialPlayerResponse;
    if (!pr || !pr.streamingData) return;
    const details = pr.videoDetails || {};
    const id = details.videoId || "";
    if (!id || id === lastVideoId) return;

    const list = [];
    const push = (f, muxed) => {
      if (!f || !f.itag) return;
      list.push({
        itag: f.itag,
        label: f.qualityLabel || f.quality || "",
        mime: f.mimeType || "",
        size: Number(f.contentLength || 0),
        muxed: !!muxed,
      });
    };
    (pr.streamingData.formats || []).forEach((f) => push(f, true));
    (pr.streamingData.adaptiveFormats || []).forEach((f) => {
      if ((f.mimeType || "").startsWith("video/")) push(f, false);
    });
    if (!list.length) return;

    lastVideoId = id;
    window.postMessage(
      {
        source: "cdm-yt",
        kind: "formats",
        videoId: id,
        title: details.title || document.title || "",
        formats: list,
      },
      "*"
    );
  }

  window.addEventListener("message", (e) => {
    if (e.data && e.data.source === "cdm-yt" && e.data.kind === "req") collect();
  });
  document.addEventListener("yt-navigate-finish", () => {
    lastVideoId = null;
    setTimeout(collect, 700);
  });
  setInterval(collect, 1000);
})();
