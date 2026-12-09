// When a download from one of your bank's sites finishes, girfan is told its name, and reads
// the file from your downloads folder.
"use strict";

if (typeof importScripts === "function") importScripts("shared.js");

chrome.downloads.onChanged.addListener(async (delta) => {
  if (delta.state?.current !== "complete") return;
  const [item] = await chrome.downloads.search({ id: delta.id });
  if (!item) return;
  const name = item.filename.split(/[\\/]/).pop();
  const { sites, sent } = await kept();
  const from = [item.referrer, item.url, item.finalUrl].map(hostOf);
  if (!KINDS.test(name) || !from.some((h) => ofSites(h, sites))) return;
  let answer;
  try {
    answer = await ask("/api/download", { method: "POST", headers: { "Content-Type": "text/plain" }, body: name });
  } catch (e) {
    answer = { ok: false, text: `girfan could not be reached: ${e.message}` };
  }
  await chrome.storage.local.set({
    sent: [{ name, ok: answer.ok, text: answer.text, at: Date.now() }, ...sent].slice(0, 20),
  });
  chrome.action.setBadgeText({ text: answer.ok ? "✓" : "!" });
  chrome.action.setBadgeBackgroundColor({ color: answer.ok ? "#167a4b" : "#b42318" });
});
