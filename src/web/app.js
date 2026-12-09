// girfan's only script, served by girfan itself. Every form works without it; with it:
// - a form marked data-autosave saves each choice as it changes, and the page updates in place;
// - a filter form marked data-autoapply shows its choice as soon as a list changes;
// - the Import form (data-upload) sends many files in parts, and shows how far it got.
"use strict";

document.documentElement.classList.add("js");

const toast = document.createElement("div");
toast.className = "toast";
toast.setAttribute("role", "status");
toast.setAttribute("aria-live", "polite");
let hide;

function say(text, bad) {
  toast.textContent = text;
  toast.classList.toggle("bad", Boolean(bad));
  toast.classList.add("on");
  clearTimeout(hide);
  hide = setTimeout(() => toast.classList.remove("on"), 5000);
}

// What the server answers to a saved change: a page whose message says how it went.
const REFUSED = /^(Not saved|Nothing deleted|No such)/;

async function save(form, field) {
  form.classList.add("busy");
  try {
    const res = await fetch(form.action, {
      method: "POST",
      body: new URLSearchParams(new FormData(form)),
      credentials: "same-origin",
    });
    if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
    const doc = new DOMParser().parseFromString(await res.text(), "text/html");
    const flash = doc.querySelector(".flash");
    if (flash) {
      say(flash.textContent, REFUSED.test(flash.textContent));
      flash.remove();
    }
    // the theme may have changed
    document.documentElement.className = `${doc.documentElement.className} js`;
    const now = document.querySelector("main");
    const next = doc.querySelector("main");
    if (now && next) {
      const y = window.scrollY;
      now.replaceWith(next);
      window.scrollTo(0, y);
      const name = field && field.name;
      const again = name && next.querySelector(`[name="${CSS.escape(name)}"]`);
      if (again) again.focus({ preventScroll: true });
    }
  } catch (e) {
    say(`Not saved: ${e.message}`, true);
  } finally {
    form.classList.remove("busy");
  }
}

// The files of the Import form in parts of at most LIMIT bytes and 25 files.
function parts(files, limit) {
  const out = [];
  let part = [];
  let size = 0;
  for (const f of files) {
    if (part.length && (size + f.size > limit || part.length >= 25)) {
      out.push(part);
      part = [];
      size = 0;
    }
    part.push(f);
    size += f.size;
  }
  if (part.length) out.push(part);
  return out;
}

async function upload(form) {
  const input = form.querySelector("input[type=file]");
  const files = Array.from(input.files);
  if (!files.length) return;
  const all = parts(files, Number(form.dataset.upload) || 20000000);
  const bar = form.querySelector("progress");
  const note = form.querySelector(".progress-note");
  const button = form.querySelector("button");
  button.disabled = true;
  form.classList.add("sending");
  bar.max = files.length;
  bar.value = 0;
  let done = 0;
  let next = "/import";
  try {
    for (const [i, part] of all.entries()) {
      note.textContent = `Reading ${done + 1}–${done + part.length} of ${files.length} files…`;
      const body = new FormData();
      for (const [k, v] of new FormData(form)) if (!(v instanceof File)) body.append(k, v);
      for (const f of part) body.append("files", f, f.name);
      const res = await fetch(form.action, {
        method: "POST",
        body,
        credentials: "same-origin",
        headers: { "X-Girfan-Batch": `${i + 1}/${all.length}` },
      });
      if (!res.ok) throw new Error((await res.text()) || `${res.status} ${res.statusText}`);
      next = await res.text();
      done += part.length;
      bar.value = done;
    }
    note.textContent = `Read ${files.length} files.`;
  } catch (e) {
    say(`Stopped after ${done} of ${files.length} files: ${e.message}`, true);
    await new Promise((r) => setTimeout(r, 2500));
  }
  window.location.assign(next);
}

document.addEventListener("change", (e) => {
  const field = e.target;
  const form = field.form;
  if (!form) return;
  if (form.matches("[data-autosave]")) {
    if (!field.checkValidity()) {
      field.reportValidity();
      return;
    }
    save(form, field);
  } else if (form.matches("[data-autoapply]") && field.tagName === "SELECT") {
    form.requestSubmit();
  }
});

document.addEventListener("submit", (e) => {
  const form = e.target;
  if (form.matches("[data-autosave]")) {
    e.preventDefault();
    save(form);
  } else if (form.matches("[data-upload]")) {
    e.preventDefault();
    upload(form);
  }
});

document.addEventListener("click", (e) => {
  if (e.target.closest("[data-print]")) window.print();
});

document.addEventListener("DOMContentLoaded", () => document.body.append(toast));
