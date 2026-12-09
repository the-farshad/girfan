// The popup: which accounts are behind, what was sent, and the settings.
"use strict";

function row(list, text, note, cls) {
  const li = document.createElement("li");
  const b = document.createElement("span");
  b.textContent = text;
  if (cls) b.className = cls;
  li.append(b);
  if (note) {
    const s = document.createElement("small");
    s.textContent = note;
    li.append(s);
  }
  list.append(li);
}

async function show() {
  const s = await kept();
  const form = document.getElementById("settings");
  form.address.value = s.address;
  form.code.value = s.code;
  form.sites.value = s.sites.join("\n");
  const sent = document.getElementById("sent");
  sent.replaceChildren();
  if (!s.sent.length) row(sent, "Nothing yet.", "", "mut");
  for (const f of s.sent.slice(0, 6)) {
    row(sent, f.name, `${new Date(f.at).toLocaleString()}: ${f.text}`, f.ok ? "ok" : "bad");
  }
  const accounts = document.getElementById("accounts");
  accounts.replaceChildren();
  try {
    const answer = await ask("/api/status");
    if (!answer.ok) throw new Error(answer.text);
    const list = JSON.parse(answer.text).accounts;
    if (!list.length) row(accounts, "No accounts yet.", "", "mut");
    for (const a of list) {
      row(accounts, a.name, a.newest ? `newest transaction ${a.newest}${a.late ? ": download newer ones" : ""}` : "no files yet",
        a.late ? "bad" : "");
    }
  } catch (e) {
    row(accounts, "girfan did not answer.", e.message, "bad");
  }
  chrome.action.setBadgeText({ text: "" });
}

document.getElementById("settings").addEventListener("submit", async (e) => {
  e.preventDefault();
  const form = e.target;
  const sites = form.sites.value
    .split(/\s+/)
    .map((s) => s.trim().replace(/^https?:\/\//, "").replace(/\/.*$/, "").toLowerCase())
    .filter(Boolean);
  await chrome.storage.local.set({ address: form.address.value.trim(), code: form.code.value.trim(), sites });
  document.getElementById("saved").textContent = "Saved.";
  show();
});

show();
