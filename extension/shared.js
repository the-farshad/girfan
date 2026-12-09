// What the extension keeps: girfan's address, the pairing code, your bank's sites, and the
// files it sent lately.
"use strict";

const SITES = ["capitalone.com", "discover.com", "card.apple.com"];

// The file kinds girfan reads.
const KINDS = /\.(csv|ofx|qfx|qbo|pdf|xlsx|xls|ods|json)$/i;

function kept() {
  return chrome.storage.local.get({ address: "http://127.0.0.1:8080", code: "", sites: SITES, sent: [] });
}

// The host name of URL, also of a blob: URL (blob:https://bank.example/…).
function hostOf(url) {
  try {
    const u = new URL(url);
    return u.protocol === "blob:" ? new URL(u.pathname).hostname : u.hostname;
  } catch {
    return "";
  }
}

// Whether HOST is one of SITES or under one.
function ofSites(host, sites) {
  return Boolean(host) && sites.some((s) => host === s || host.endsWith(`.${s}`));
}

async function ask(path, init = {}) {
  const { address, code } = await kept();
  const res = await fetch(`${address.replace(/\/+$/, "")}${path}`, {
    ...init,
    headers: { ...(init.headers || {}), Authorization: `Bearer ${code}` },
  });
  return { ok: res.ok, status: res.status, text: await res.text() };
}
