const $ = (s) => document.querySelector(s);
const E = Object.fromEntries(
  ["app", "list", "detail", "rows", "scroll", "more", "q", "status", "unread", "clear-all", "view", "confirm", "toast", "empty", "none", "none-title", "none-clear", "copy-cmd", "cmd", "back", "eml", "del", "c-title", "c-text", "c-ok"].map((id) => [id, $("#" + id)]),
);
const PAGE = 50;
const RAW_CAP = 500 * 1024;
const S = { q: "", msgs: [], total: 0, unread: 0, matched: 0, ready: false, busy: false, req: 0, sel: null, d: null, codes: [], tab: "", tok: 0, cache: {}, offline: false, scrolled: false };
const rows = new Map();
const fresh = new Set();
const wide = matchMedia("(min-width: 900px)");

const h = (tag, props, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (v === true) e.setAttribute(k, "");
    else if (v !== false && v != null) e.setAttribute(k, v);
  }
  e.append(...kids.flat().filter((k) => k != null && k !== false));
  return e;
};
const api = async (path, opts) => {
  const r = await fetch(path, opts);
  if (!r.ok) throw Object.assign(new Error(r.statusText), { status: r.status });
  return r;
};
const json = (path) => api(path).then((r) => r.json());
const debounce = (fn, ms) => {
  let t;
  return () => {
    clearTimeout(t);
    t = setTimeout(fn, ms);
  };
};

const dayStart = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate());
const fWeek = new Intl.DateTimeFormat("en", { weekday: "short" });
const fDay = new Intl.DateTimeFormat("en", { month: "short", day: "numeric" });
const fDayY = new Intl.DateTimeFormat("en", { month: "short", day: "numeric", year: "numeric" });
const fFull = new Intl.DateTimeFormat("en", { weekday: "short", year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const ago = (iso) => {
  const d = new Date(iso);
  const now = new Date();
  const s = (now - d) / 1000;
  const days = Math.round((dayStart(now) - dayStart(d)) / 864e5);
  if (s < 45) return "now";
  if (days <= 0) return s < 3600 ? Math.max(1, Math.floor(s / 60)) + "m" : Math.floor(s / 3600) + "h";
  if (days === 1) return "Yesterday";
  if (days < 7) return fWeek.format(d);
  return (d.getFullYear() === now.getFullYear() ? fDay : fDayY).format(d);
};
const size = (n) => (n < 1024 ? `${n} B` : n < 1048576 ? `${+(n / 1024).toFixed(1)} KB` : `${+(n / 1048576).toFixed(1)} MB`);
const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
const who = (a) => (a ? a.Name || a.Address : "");

let toastTimer;
const toast = (msg) => {
  E.toast.textContent = msg;
  E.toast.toggleAttribute("data-show", true);
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => E.toast.removeAttribute("data-show"), 4000);
};
const copy = async (text, btn) => {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const t = h("textarea", { style: "position:fixed;opacity:0" });
    t.value = text;
    document.body.append(t);
    t.select();
    document.execCommand("copy");
    t.remove();
  }
  const label = btn.dataset.label ?? (btn.dataset.label = btn.textContent);
  btn.textContent = "Copied";
  setTimeout(() => (btn.textContent = label), 1500);
};

/* list */

const clipSvg = '<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13 7.5 8 12.5a3 3 0 0 1-4.2-4.2l5.3-5.3a2 2 0 0 1 2.8 2.8L6.6 11a1 1 0 0 1-1.4-1.4l4.6-4.6"/></svg>';
const set = (el, t) => {
  if (el.textContent !== t) el.textContent = t;
};

function buildRow(id) {
  const r = {
    unreadLabel: h("span", { class: "sr" }, "Unread"),
    from: h("span", { class: "from" }),
    time: h("time"),
    clip: h("span", { class: "clip", role: "img", "aria-label": "Has attachments" }),
    subj: h("span", { class: "subj" }),
    snip: h("span", { class: "snip" }),
  };
  r.clip.innerHTML = clipSvg;
  r.btn = h("button", { class: "row", type: "button", onclick: () => id !== S.sel && nav(id, false) }, h("span", { class: "dot" }, r.unreadLabel), r.from, h("span", { class: "meta" }, r.clip, r.time), r.subj, r.snip);
  r.li = h("li", {}, r.btn);
  return r;
}

function fillRow(r, m) {
  r.btn.toggleAttribute("data-unread", !m.Read);
  r.unreadLabel.hidden = m.Read;
  set(r.from, who(m.From) || "No sender");
  set(r.subj, m.Subject || "No subject");
  r.subj.classList.toggle("dim", !m.Subject);
  set(r.snip, m.Snippet || "");
  r.snip.hidden = !m.Snippet;
  r.time.textContent = ago(m.Created);
  r.time.dateTime = m.Created;
  r.time.title = fFull.format(new Date(m.Created));
  r.clip.hidden = !m.Attachments;
}

const io = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && loadMore(), { root: E.scroll, rootMargin: "300px" });

function renderList() {
  const empty = S.ready && S.total === 0 && !S.q;
  E.app.classList.toggle("empty", empty);
  E.empty.hidden = !empty;
  E.none.hidden = !(S.ready && S.q && S.matched === 0);
  E["none-title"].textContent = `No results for “${S.q}”`;
  E["clear-all"].hidden = !S.total;
  E.unread.textContent = S.unread ? `${S.unread} unread` : "";
  document.title = (S.unread ? `(${S.unread}) ` : "") + "feathermail";

  const want = new Set(S.msgs.map((m) => m.ID));
  for (const [id, r] of rows) {
    if (!want.has(id)) {
      r.li.remove();
      rows.delete(id);
    }
  }
  S.msgs.forEach((m, i) => {
    let r = rows.get(m.ID);
    if (!r) {
      r = buildRow(m.ID);
      rows.set(m.ID, r);
      if (fresh.has(m.ID)) r.li.classList.add("enter");
    }
    fillRow(r, m);
    const cur = E.rows.children[i];
    if (cur !== r.li) E.rows.insertBefore(r.li, cur || null);
  });
  fresh.clear();
  if (!S.sel && !S.d) showPlaceholder();
  markSel();
  renderStatus();
  io.disconnect();
  if (S.msgs.length < S.matched) io.observe(E.more);
  if (!S.scrolled && S.sel && rows.has(S.sel)) {
    S.scrolled = true;
    rows.get(S.sel).li.scrollIntoView({ block: "center" });
  }
}

function renderStatus() {
  E.status.textContent = S.offline ? "Connection lost. Reconnecting…" : S.q && S.matched ? plural(S.matched, "result", "results") : "";
}

function markSel() {
  const roving = S.sel && rows.has(S.sel) ? S.sel : S.msgs[0]?.ID;
  for (const [id, r] of rows) {
    if (id === S.sel) r.btn.setAttribute("aria-current", "true");
    else r.btn.removeAttribute("aria-current");
    r.btn.tabIndex = id === roving ? 0 : -1;
  }
}

async function refresh() {
  const req = ++S.req;
  const q = S.q;
  const limit = Math.max(PAGE, S.msgs.length);
  const url = (q ? `/api/v1/search?query=${encodeURIComponent(q)}&` : "/api/v1/messages?") + `start=0&limit=${limit}`;
  let r;
  try {
    r = await json(url);
  } catch {
    return;
  }
  if (req !== S.req) return;
  Object.assign(S, { msgs: r.messages, total: r.total, unread: r.unread, matched: r.messages_count, ready: true });
  renderList();
}

async function loadMore() {
  if (S.busy) return;
  S.busy = true;
  const req = S.req;
  const q = S.q;
  try {
    const r = await json((q ? `/api/v1/search?query=${encodeURIComponent(q)}&` : "/api/v1/messages?") + `start=${S.msgs.length}&limit=${PAGE}`);
    if (req !== S.req) return;
    const have = new Set(S.msgs.map((m) => m.ID));
    S.msgs = [...S.msgs, ...r.messages.filter((m) => !have.has(m.ID))];
    S.matched = r.messages_count;
    renderList();
  } catch {
    /* the next refresh retries */
  } finally {
    S.busy = false;
  }
}

const settle = debounce(refresh, 150);

function insertLocal(m) {
  if (S.msgs.some((x) => x.ID === m.ID)) return;
  S.total++;
  if (!m.Read) S.unread++;
  if (!S.q) {
    S.msgs.unshift(m);
    S.matched++;
    fresh.add(m.ID);
  }
  renderList();
  settle();
}

function updateLocal(m) {
  const i = S.msgs.findIndex((x) => x.ID === m.ID);
  if (i >= 0) {
    if (S.msgs[i].Read !== m.Read) S.unread = Math.max(0, S.unread + (m.Read ? -1 : 1));
    S.msgs[i] = m;
    renderList();
  }
  settle();
}

function removeLocal(ids) {
  const gone = new Set(ids);
  const removed = S.msgs.filter((m) => gone.has(m.ID));
  S.msgs = S.msgs.filter((m) => !gone.has(m.ID));
  S.total = Math.max(0, S.total - ids.length);
  S.matched = Math.max(0, S.matched - removed.length);
  S.unread = Math.max(0, S.unread - removed.filter((m) => !m.Read).length);
  if (S.sel && gone.has(S.sel)) nav(null, true);
  renderList();
  settle();
}

function clearLocal() {
  Object.assign(S, { msgs: [], total: 0, unread: 0, matched: 0 });
  if (S.sel) nav(null, true);
  renderList();
}

/* routing */

function nav(id, replace) {
  const url = id ? `#/${encodeURIComponent(id)}` : "#/";
  if (replace) history.replaceState(history.state, "", url);
  else history.pushState(S.sel ? { fm: 1 } : { fm: 1, root: 1 }, "", url);
  route();
}
const close = () => (history.state?.root ? history.back() : nav(null, true));
const hashId = () => {
  try {
    return decodeURIComponent(location.hash.replace(/^#\/?/, "")) || null;
  } catch {
    return null;
  }
};

function layout() {
  const detail = E.app.dataset.view === "detail";
  E.list.inert = !wide.matches && detail;
  E.detail.inert = !wide.matches && !detail;
}
wide.addEventListener("change", layout);

function route() {
  const id = hashId();
  const prev = S.sel;
  E.app.dataset.view = id ? "detail" : "list";
  layout();
  if (id === prev && (!id || S.d?.ID === id)) return;
  S.sel = id;
  markSel();
  if (!id) {
    S.tok++;
    showPlaceholder();
    if (prev && !wide.matches) focusRow(prev);
    return;
  }
  if (!prev) blank();
  openDetail(id, true);
}

function focusRow(id) {
  const r = rows.get(id);
  if (!r) return;
  r.btn.focus({ preventScroll: true });
  r.li.scrollIntoView({ block: "nearest" });
}

/* detail */

function blank() {
  S.d = null;
  E.detail.toggleAttribute("data-empty", true);
  E.view.replaceChildren();
}
function showPlaceholder() {
  blank();
  if (S.total) E.view.append(h("p", { class: "hint" }, "Select a message to read it."));
}
function showHint(text) {
  blank();
  E.view.append(h("p", { class: "hint" }, text));
}

async function openDetail(id, focus) {
  const tok = ++S.tok;
  const m = encodeURIComponent(id);
  try {
    const [d, c] = await Promise.all([json(`/api/v1/message/${m}`), json(`/api/v1/message/${m}/codes`).catch(() => ({ Codes: [] }))]);
    if (tok !== S.tok) return;
    S.d = d;
    S.codes = c.Codes;
    const row = S.msgs.find((x) => x.ID === id);
    if (row && !row.Read) {
      row.Read = true;
      S.unread = Math.max(0, S.unread - 1);
      renderList();
    }
    renderDetail();
    if (focus && !wide.matches) E.back.focus({ preventScroll: true });
  } catch (e) {
    if (tok !== S.tok) return;
    showHint(e.status === 404 ? "This message no longer exists." : "Couldn’t load this message.");
  }
}

const person = (a) => (a.Name ? h("span", { class: "who" }, h("b", {}, a.Name), " ", h("span", { class: "addr" }, `<${a.Address}>`)) : h("span", { class: "who" }, a.Address));
const people = (list) => list.flatMap((a, i) => (i ? [", ", person(a)] : [person(a)]));

function renderDetail() {
  const d = S.d;
  const files = [...d.Attachments, ...d.Inline];
  S.cache = {};
  const code = S.codes[0];
  const fields = [
    ["From", d.From ? person(d.From) : "Unknown"],
    d.To.length && ["To", people(d.To)],
    d.Cc.length && ["Cc", people(d.Cc)],
    d.Bcc.length && ["Bcc", people(d.Bcc)],
    ["Date", fFull.format(new Date(d.Date || d.Created))],
    d.Tags.length && ["Tags", d.Tags.map((t) => h("span", { class: "tag" }, t))],
    code && ["Code", [h("code", { class: "code" }, code), h("button", { class: "btn link", type: "button", onclick: (e) => copy(code, e.currentTarget) }, "Copy")]],
  ].filter(Boolean);
  const defs = [
    ["html", "HTML", d.HTML.trim()],
    ["text", "Text", d.Text.trim()],
    ["headers", "Headers", true],
    ["raw", "Raw", true],
    ["files", "Attachments", files.length],
  ].filter((t) => t[2]);
  S.tab = defs[0][0];

  const ind = h("span", { class: "ind" });
  const tabs = h(
    "div",
    { class: "tabs", role: "tablist", "aria-label": "Message parts", onkeydown: tabKeys },
    defs.map(([id, label]) => h("button", { class: "tab", type: "button", role: "tab", id: "t-" + id, "data-tab": id, "aria-controls": "panel", onclick: () => showTab(id) }, label, id === "files" ? h("span", { class: "n" }, String(files.length)) : null)),
    ind,
  );
  E.view.replaceChildren(
    h("div", { class: "head" }, h("h2", { class: "subject" }, d.Subject || "No subject"), h("dl", { class: "fields" }, fields.flatMap(([k, v]) => [h("dt", {}, k), h("dd", {}, v)]))),
    tabs,
    h("div", { class: "panel", id: "panel", role: "tabpanel" }),
  );
  E.eml.href = `/view/${encodeURIComponent(d.ID)}.eml`;
  E.detail.removeAttribute("data-empty");
  showTab(S.tab);
  requestAnimationFrame(() => ind.classList.add("ready"));
}

function tabKeys(e) {
  const btns = [...e.currentTarget.querySelectorAll(".tab")];
  const i = btns.indexOf(document.activeElement);
  const next = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: btns.length - 1 }[e.key];
  if (next == null || i < 0) return;
  e.preventDefault();
  const b = btns[(next + btns.length) % btns.length];
  b.focus();
  showTab(b.dataset.tab);
}

async function showTab(id) {
  S.tab = id;
  const mid = S.d.ID;
  const tabs = E.view.querySelector(".tabs");
  const panel = E.view.querySelector(".panel");
  for (const b of tabs.querySelectorAll(".tab")) {
    const on = b.dataset.tab === id;
    b.setAttribute("aria-selected", on);
    b.tabIndex = on ? 0 : -1;
    if (on) {
      const ind = tabs.querySelector(".ind");
      ind.style.transform = `translateX(${b.offsetLeft}px) scaleX(${b.offsetWidth})`;
      panel.setAttribute("aria-labelledby", b.id);
    }
  }
  panel.dataset.kind = id;
  let node;
  try {
    node = await tabContent(id);
  } catch {
    node = h("p", { class: "hint" }, "Couldn’t load this tab.");
  }
  if (S.d?.ID !== mid || S.tab !== id) return;
  panel.replaceChildren(node);
  panel.scrollTop = 0;
}

async function tabContent(id) {
  const d = S.d;
  const m = encodeURIComponent(d.ID);
  if (id === "html") return h("iframe", { class: "mail", title: "Message body", sandbox: "allow-popups allow-popups-to-escape-sandbox", src: `/view/${m}.html` });
  if (id === "text") return h("pre", { class: "text" }, d.Text);
  if (id === "headers") {
    const hd = (S.cache.headers ??= await json(`/api/v1/message/${m}/headers`));
    return h("dl", { class: "hdrs" }, Object.entries(hd).map(([k, v]) => h("div", {}, h("dt", {}, k), h("dd", {}, v.join("\n")))));
  }
  if (id === "raw") {
    const text = (S.cache.raw ??= await api(`/api/v1/message/${m}/raw`).then((r) => r.text()));
    const cut = text.length > RAW_CAP;
    return h("div", {}, cut ? h("p", { class: "note" }, `Showing the first ${size(RAW_CAP)}. Download the .eml for the full source.`) : null, h("pre", {}, cut ? text.slice(0, RAW_CAP) : text));
  }
  const part = (p) =>
    h(
      "li",
      { class: "file" },
      p.ContentType.startsWith("image/") ? h("img", { src: `/api/v1/message/${m}/part/${encodeURIComponent(p.PartID)}`, alt: "", loading: "lazy" }) : null,
      h("div", {}, h("a", { href: `/api/v1/message/${m}/part/${encodeURIComponent(p.PartID)}`, download: p.FileName || "attachment" }, p.FileName || "Unnamed file"), h("small", {}, `${p.ContentType} · ${size(p.Size)}`)),
    );
  const both = d.Attachments.length && d.Inline.length;
  return h("ul", { class: "files" }, both ? h("h3", {}, "Attachments") : null, d.Attachments.map(part), both ? h("h3", {}, "Inline") : null, d.Inline.map(part));
}

addEventListener("resize", () => {
  const b = E.view.querySelector(".tab[aria-selected=true]");
  if (b) E.view.querySelector(".ind").style.transform = `translateX(${b.offsetLeft}px) scaleX(${b.offsetWidth})`;
});

/* actions */

async function remove(id) {
  const i = S.msgs.findIndex((m) => m.ID === id);
  const next = wide.matches ? (S.msgs[i + 1] ?? S.msgs[i - 1]) : null;
  const gone = id === S.sel;
  if (gone) nav(next?.ID ?? null, true);
  removeLocal([id]);
  if (gone && next) focusRow(next.ID);
  try {
    await api("/api/v1/messages", { method: "DELETE", headers: { "content-type": "application/json" }, body: JSON.stringify({ IDs: [id] }) });
  } catch {
    toast("Couldn’t delete the message. Try again.");
    refresh();
  }
}

E.del.onclick = () => S.sel && remove(S.sel);
E.back.onclick = close;
json("/api/v1/info")
  .then((info) => {
    const host = `localhost:${info.SmtpPort}`;
    document.querySelectorAll(".smtp-host").forEach((el) => (el.textContent = host));
    E.cmd.textContent = E.cmd.textContent.replace("localhost:1025", host);
  })
  .catch(() => {});
E["copy-cmd"].onclick = (e) => copy(E.cmd.textContent, e.currentTarget);
E["none-clear"].onclick = () => {
  E.q.value = "";
  S.q = "";
  refresh();
  E.q.focus();
};
E["clear-all"].onclick = () => {
  const n = S.total;
  E["c-title"].textContent = n === 1 ? "Delete this message?" : `Delete all ${n} messages?`;
  E["c-text"].textContent = (S.q && S.matched < n ? "This includes messages your search hides. " : "") + "This can’t be undone.";
  E["c-ok"].textContent = n === 1 ? "Delete message" : `Delete ${n} messages`;
  E.confirm.returnValue = "";
  E.confirm.showModal();
};
E.confirm.addEventListener("click", (e) => e.target === E.confirm && E.confirm.close());
E.confirm.addEventListener("close", async () => {
  if (E.confirm.returnValue !== "ok") return;
  try {
    await api("/api/v1/messages", { method: "DELETE" });
    clearLocal();
  } catch {
    toast("Couldn’t delete the messages. Try again.");
  }
});

const onSearch = debounce(() => {
  const q = E.q.value.trim();
  if (q === S.q) return;
  S.q = q;
  E.scroll.scrollTop = 0;
  refresh();
}, 200);
E.q.addEventListener("input", onSearch);
E.q.addEventListener("keydown", (e) => {
  if ((e.key === "ArrowDown" || e.key === "Enter") && S.msgs[0]) {
    e.preventDefault();
    E.q.blur();
    const id = S.sel && rows.has(S.sel) ? S.sel : S.msgs[0].ID;
    if (id !== S.sel) nav(id, !!S.sel);
    focusRow(id);
  } else if (e.key === "Escape") E.q.blur();
});

function move(delta) {
  const i = S.sel ? S.msgs.findIndex((m) => m.ID === S.sel) : -1;
  const m = S.msgs[i < 0 ? (delta > 0 ? 0 : S.msgs.length - 1) : i + delta];
  if (!m) return delta > 0 && loadMore();
  nav(m.ID, !!S.sel);
  focusRow(m.ID);
}

addEventListener("keydown", (e) => {
  if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey || E.confirm.open) return;
  const t = e.target;
  if (t.matches?.("input, textarea, select, [contenteditable]")) return;
  const act = {
    j: () => move(1),
    ArrowDown: () => move(1),
    k: () => move(-1),
    ArrowUp: () => move(-1),
    "/": () => (E.q.focus(), E.q.select()),
    Escape: () => S.sel && close(),
    Delete: () => S.sel && remove(S.sel),
    Backspace: () => S.sel && remove(S.sel),
  }[e.key];
  if (!act) return;
  e.preventDefault();
  act();
});

/* live updates */

let offTimer;
const es = new EventSource("/api/events");
let opened = false;
es.onopen = () => {
  clearTimeout(offTimer);
  S.offline = false;
  renderStatus();
  if (opened || !S.ready) refresh();
  opened = true;
};
es.onerror = () => {
  clearTimeout(offTimer);
  offTimer = setTimeout(() => {
    S.offline = true;
    renderStatus();
  }, 1500);
};
es.onmessage = (e) => {
  let ev;
  try {
    ev = JSON.parse(e.data);
  } catch {
    return;
  }
  if (ev.Type === "new") insertLocal(ev.Data);
  else if (ev.Type === "update") updateLocal(ev.Data);
  else if (ev.Type === "delete") removeLocal(ev.Data.IDs);
  else if (ev.Type === "truncate") clearLocal();
  else if (ev.Type === "reload") refresh();
};

addEventListener("hashchange", route);
setInterval(() => {
  for (const r of rows.values()) r.time.textContent = ago(r.time.dateTime);
}, 30000);

S.sel = hashId();
E.app.dataset.view = S.sel ? "detail" : "list";
layout();
if (S.sel) openDetail(S.sel);
refresh();
