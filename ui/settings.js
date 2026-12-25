// Settings window. Every change is saved straight away.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const PLAN = { codex: "ChatGPT plan", claude: "Claude plan" };
const groupOf = (p) => (p.local ? "local" : p.kind === "cli" ? "plan" : "cloud");
let S = null;
let saveTimer = null;

function el(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text != null) node.textContent = text;
  return node;
}

function toast(text) {
  const t = $("toast");
  t.textContent = text;
  t.classList.add("show");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => t.classList.remove("show"), 1400);
}

function msg(id, text, kind) {
  const m = $(id);
  m.textContent = text || "";
  m.className = "msg" + (kind ? " " + kind : "");
}

async function saveNow() {
  clearTimeout(saveTimer);
  saveTimer = null;
  try {
    const warnings = await invoke("save_config", { config: S.config });
    showHotkeyWarnings(warnings);
    toast(warnings.length ? "Saved, but a shortcut needs attention" : "Saved");
  } catch (e) {
    toast(String(e));
  }
}

function save() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(saveNow, 400);
}

// ---- tabs -------------------------------------------------------------------

function showTab(name) {
  document.querySelectorAll("nav button").forEach((x) => x.classList.toggle("on", x.dataset.tab === name));
  document.querySelectorAll("main section").forEach((sec) => (sec.hidden = sec.id !== "tab-" + name));
  if (name === "permissions") renderPermissions();
  if (name === "remote") renderRemote();
  if (name === "memory") renderMemory();
  if (name === "shortcuts") renderHotkeys();
  if (name === "voice") renderVoice();
  if (name === "look") renderLook();
}

document.querySelectorAll("nav button").forEach((b) => b.addEventListener("click", () => showTab(b.dataset.tab)));

// ---- model providers --------------------------------------------------------

function spec(id) { return S.providers.find((p) => p.id === id); }
function saved(id) { return (S.config.providers[id] ??= { api_key: "", base_url: "", model: "" }); }
function isReady(p) {
  const s = S.config.providers[p.id];
  if (p.kind === "cli") return S.config.provider === p.id;
  if (p.needs_key) return !!s?.api_key;
  return p.id === "custom" ? !!s?.base_url : !!s?.model;
}

// Each provider's own logo, in its own colours, on a white tile.
function icon(p) {
  const tile = el("span", "picon");
  const img = el("img");
  img.src = `icons/p/${p.id}.svg`;
  img.alt = "";
  tile.append(img);
  return tile;
}

function renderProviders() {
  for (const group of ["local", "plan", "cloud"]) {
    const grid = $("grid-" + group);
    grid.replaceChildren();
    for (const p of S.providers.filter((x) => groupOf(x) === group)) {
      const card = el("button", "prov" + (S.config.provider === p.id ? " on" : ""));
      const text = el("div");
      text.append(el("div", "name", p.name), el("div", "tag", p.local ? "Free, private" : PLAN[p.id] || (p.needs_key ? "API key" : "Your endpoint")));
      card.append(icon(p), text);
      if (isReady(p)) card.append(el("span", "ready"));
      card.addEventListener("click", () => selectProvider(p.id));
      grid.append(card);
    }
  }
}

function selectProvider(id) {
  S.config.provider = id;
  saved(id);
  save();
  renderProviders();
  renderProviderForm();
  const p = spec(id);
  if (p.kind === "cli") checkCli(id);
  else loadModels(true);
}

// Says whether the command-line program is installed, or how to install it.
async function checkCli(id) {
  try {
    const found = await invoke("cli_status", { provider: id });
    if (id === S.config.provider) msg("p-msg", `Found ${found}. Press Test to check that it is signed in.`, "ok");
  } catch (e) {
    if (id === S.config.provider) msg("p-msg", String(e), "bad");
  }
}

let modelList = [];
let fetchTimer = null;

// A provider is usable for listing once it has what it needs to answer.
function canList(p) {
  const st = saved(p.id);
  if (p.kind === "cli") return false;
  if (p.needs_key) return !!st.api_key;
  return p.id === "custom" ? !!st.base_url : true;
}

function renderProviderForm() {
  const p = spec(S.config.provider);
  $("prov-form").hidden = !p;
  if (!p) return;
  const st = saved(p.id);
  const cli = p.kind === "cli";
  $("f-key").hidden = cli || (!p.needs_key && p.id !== "custom" && p.id !== "litellm");
  $("p-base-label").textContent = cli ? "Program path" : "Base URL";
  $("p-getkey").hidden = !p.key_url || !p.needs_key;
  $("p-key").value = st.api_key;
  $("p-key").placeholder = p.needs_key ? `Paste your ${p.name} key` : "Optional";
  $("p-base").value = st.base_url;
  $("p-base").placeholder = cli ? "Found automatically. Only fill this in if it is not." : p.base_url || "https://your-server/v1";
  $("p-model").placeholder = cli ? "Optional. Leave empty for the program's default." : "Search or type a model id";
  $("p-model").value = st.model || p.default_model;
  $("p-refresh").hidden = cli;
  $("f-pull").hidden = p.id !== "ollama";
  $("pull-bar").hidden = true;
  modelList = [];
  showModelFields();
  msg("p-msg", p.local ? `Start ${p.name} first. Choose a model that accepts images.` : cli ? `Uses your ${PLAN[p.id]} through ${p.name}, with no API key. Each step is a little slower than a direct API.` : p.needs_key && !st.api_key ? "Add your API key and the models will load by themselves." : "");
}

// The model field and list stay out of the way until there is a key to list models with.
function showModelFields() {
  renderThinking();
  const p = spec(S.config.provider);
  const ready = p.kind === "cli" || canList(p);
  $("f-model").hidden = !ready;
  $("f-base").hidden = p.needs_key && !ready;
  renderModelList();
}

function rank(model, typed) {
  const name = model.toLowerCase();
  if (name.startsWith(typed)) return 0;
  if (name.includes("/" + typed)) return 1;
  return 2;
}

function renderModelList() {
  const box = $("p-model-list");
  const p = spec(S.config.provider);
  const typed = $("p-model").value.trim().toLowerCase();
  const current = saved(p.id).model;
  // Typing searches the list. Only a full model id counts as "chosen", and
  // then the whole list shows again so another can be picked.
  const chosen = modelList.some((m) => m.toLowerCase() === typed);
  const words = typed.split(/\s+/).filter(Boolean);
  const shown = !typed || chosen ? modelList : modelList.filter((m) => words.every((w) => m.toLowerCase().includes(w)));
  // Names that start with what was typed, or have it right after the "/", come first.
  if (typed && !chosen) shown.sort((a, b) => rank(a, typed) - rank(b, typed) || a.localeCompare(b));
  box.hidden = $("f-model").hidden || !modelList.length;
  if (!shown.length) {
    box.replaceChildren(el("div", "none", `No model matches "${$("p-model").value.trim()}". You can still use it as typed.`));
    return;
  }
  // A half-typed name is not a model: say so, or tasks fail later with no clear reason.
  const warn = typed && !chosen ? [el("div", "none warn", `"${$("p-model").value.trim()}" is not a full model id. Pick one below.`)] : [];
  box.replaceChildren(
    ...warn,
    ...shown.slice(0, 400).map((m) => {
      const row = el("button", m === current ? "on" : "", m);
      row.addEventListener("click", () => {
        saved(p.id).model = m;
        $("p-model").value = m;
        save();
        renderProviders();
        renderModelList();
      });
      return row;
    })
  );
}

async function loadModels(quiet) {
  const id = S.config.provider;
  if (!canList(spec(id))) return;
  if (!quiet) msg("p-msg", "Loading models…");
  try {
    const list = await invoke("list_models", { provider: id, settings: saved(id) });
    if (id !== S.config.provider) return;
    modelList = list;
    renderModelList();
    msg("p-msg", list.length ? `${list.length} models. Pick one below, then press Test.` : "No models found.", list.length ? "ok" : "bad");
  } catch (e) {
    if (id !== S.config.provider) return;
    modelList = [];
    renderModelList();
    msg("p-msg", String(e), "bad");
  }
}

for (const [inputId, key] of [["p-key", "api_key"], ["p-base", "base_url"], ["p-model", "model"]]) {
  $(inputId).addEventListener("input", (e) => {
    saved(S.config.provider)[key] = e.target.value.trim();
    save();
    if (key === "model") return renderModelList();
    renderProviders();
    showModelFields();
    // A new key or address: fetch the list once typing pauses.
    clearTimeout(fetchTimer);
    fetchTimer = setTimeout(async () => { await saveNow(); loadModels(false); }, 800);
  });
}
$("p-refresh").addEventListener("click", () => loadModels(false));
$("p-getkey").addEventListener("click", () => invoke("open_external", { url: spec(S.config.provider).key_url }));
$("p-test").addEventListener("click", async () => {
  await saveNow();
  msg("p-msg", "Testing…");
  try {
    msg("p-msg", await invoke("test_provider", { provider: S.config.provider }), "ok");
  } catch (e) {
    msg("p-msg", String(e), "bad");
  }
});
$("p-pull-go").addEventListener("click", async () => {
  const name = $("p-pull").value.trim();
  $("pull-bar").hidden = false;
  msg("p-msg", "Starting download…");
  try {
    await invoke("ollama_pull", { name });
    msg("p-msg", `${name} is ready.`, "ok");
    saved("ollama").model = name;
    $("p-model").value = name;
    save();
    loadModels(true);
  } catch (e) {
    msg("p-msg", String(e), "bad");
  }
  $("pull-bar").hidden = true;
});

// ---- voice ------------------------------------------------------------------

const LISTEN_HELP = {
  click: "Click the mic or press the Talk shortcut, then speak. It sends when you stop.",
  always: "The microphone stays open. Everything you say is taken as a request, one after another, even while Nanodive is working. Say \"stop\" to stop a task.",
  wake: "The microphone stays open, but Nanodive only acts when you start with one of your phrases. Use any words, in any language. Everything is recognised on this computer and the rest is thrown away.",
};
function renderListen() {
  const stt = S.config.stt;
  // A wake phrase means an always-open microphone, so it is only offered when nothing leaves this computer.
  const local = stt.mode === "local";
  const mode = stt.listen === "wake" && !local ? "click" : stt.listen;
  document.querySelectorAll("#stt-listen button").forEach((b) => { b.classList.toggle("on", b.dataset.v === mode); b.disabled = b.dataset.v === "wake" && !local; });
  $("stt-listen-sub").textContent = LISTEN_HELP[mode] + (local ? "" : " A wake phrase needs voice set to \"On this computer\".");
  $("f-wake").hidden = $("f-follow").hidden = mode !== "wake";
  $("stt-phrases").value = stt.wake_phrases;
  $("stt-follow").value = stt.follow_seconds;
  $("stt-follow-label").textContent = stt.follow_seconds ? `For ${stt.follow_seconds} seconds after a request, the next one needs no phrase. Your model decides whether it was meant for it.` : "Off. Every request must start with a phrase.";
  $("stt-pause").value = stt.pause_ms;
  $("stt-pause-label").textContent = `${(stt.pause_ms / 1000).toFixed(2)} seconds of silence. Shorter is faster; longer suits slow or thoughtful speech.`;
}
document.querySelectorAll("#stt-listen button").forEach((b) => b.addEventListener("click", () => { S.config.stt.listen = b.dataset.v; save(); renderListen(); }));
$("stt-phrases").addEventListener("input", (e) => { S.config.stt.wake_phrases = e.target.value; save(); });
$("stt-follow").addEventListener("input", (e) => { S.config.stt.follow_seconds = Number(e.target.value); save(); renderListen(); });
$("stt-pause").addEventListener("input", (e) => { S.config.stt.pause_ms = Number(e.target.value); save(); renderListen(); });

// ---- thinking -------------------------------------------------------------------

const THINK_HELP = {
  off: "Fastest. The model answers straight away, which suits clicking, opening and typing. Some models cannot stop thinking; those think as little as they can.",
  low: "A short think before each step. A good balance for most models.",
  high: "Slowest, often twice as long per step. For long or tricky tasks.",
};
function renderLookup() {
  if (document.activeElement !== $("exa-key")) $("exa-key").value = S.config.exa_key || "";
}
$("exa-key").addEventListener("input", (e) => { S.config.exa_key = e.target.value.trim(); save(); msg("exa-msg", ""); });
$("exa-get").addEventListener("click", () => invoke("open_external", { url: "https://dashboard.exa.ai/api-keys" }));
$("exa-test").addEventListener("click", async () => {
  if (!S.config.exa_key) return msg("exa-msg", "Paste a key first.", "err");
  msg("exa-msg", "Searching…");
  try { msg("exa-msg", await invoke("exa_test", { key: S.config.exa_key }), "ok"); } catch (e) { msg("exa-msg", String(e), "err"); }
});

function renderThinking() {
  renderLookup();
  const level = THINK_HELP[S.config.thinking] ? S.config.thinking : "low";
  document.querySelectorAll("#think-seg button").forEach((b) => b.classList.toggle("on", b.dataset.v === level));
  $("think-help").textContent = THINK_HELP[level];
}
document.querySelectorAll("#think-seg button").forEach((b) =>
  b.addEventListener("click", () => { S.config.thinking = b.dataset.v; save(); renderThinking(); })
);

// ---- memory -------------------------------------------------------------------

let memoryTimers = {};
async function renderMemory() {
  $("mem-on").checked = S.config.memory;
  $("mem-learn").checked = S.config.memory_learn;
  $("replay-on").checked = S.config.replay;
  showReplayCount();
  const data = await invoke("memory_get");
  $("mem-folder").textContent = data.folder;
  $("mem-notes").replaceChildren(...data.notes.map((note) => {
    const box = el("div");
    const area = el("textarea", "note");
    area.value = note.text;
    area.spellcheck = false;
    area.rows = note.id === "history" ? 8 : 9;
    area.setAttribute("aria-label", note.title);
    const state = el("span", "hint", "");
    area.addEventListener("input", () => {
      state.textContent = "Saving…";
      clearTimeout(memoryTimers[note.id]);
      memoryTimers[note.id] = setTimeout(async () => {
        try { await invoke("memory_set", { id: note.id, text: area.value }); state.textContent = "Saved"; } catch (e) { state.textContent = String(e); }
      }, 500);
    });
    const head = el("div", "note-head");
    head.append(el("h2", null, `${note.title} · ${note.id}.md`), state);
    box.append(head, el("p", "hint", note.hint), area);
    return box;
  }));
}
$("mem-on").addEventListener("change", (e) => { S.config.memory = e.target.checked; save(); });
$("mem-learn").addEventListener("change", (e) => { S.config.memory_learn = e.target.checked; save(); });
$("replay-on").addEventListener("change", (e) => { S.config.replay = e.target.checked; save(); });
async function showReplayCount() {
  const n = await invoke("replay_count");
  $("replay-count").textContent = n === 1 ? "1 kept." : `${n} kept.`;
  $("replay-clear").disabled = n === 0;
}
$("replay-clear").addEventListener("click", async () => { await invoke("replay_clear"); showReplayCount(); });
$("mem-open").addEventListener("click", () => invoke("memory_open").catch((e) => toast(String(e))));

async function renderVoice() {
  const stt = S.config.stt;
  if (!S.local_stt && stt.mode === "local") stt.mode = "api";
  document.querySelectorAll("#stt-mode button").forEach((b) => {
    b.classList.toggle("on", b.dataset.v === stt.mode);
    if (b.dataset.v === "local") b.hidden = !S.local_stt;
  });
  $("stt-local").hidden = stt.mode !== "local";
  $("stt-api").hidden = stt.mode !== "api";
  $("stt-common").hidden = stt.mode === "off";
  $("stt-lang").value = stt.language === "auto" ? "" : stt.language;
  renderListen();
  $("stt-model").value = stt.api_model;
  $("stt-prov").replaceChildren(
    ...S.providers.filter((p) => p.kind === "openai").map((p) => Object.assign(el("option", null, p.name), { value: p.id, selected: p.id === stt.api_provider }))
  );
  const mics = await invoke("list_mics");
  $("stt-mic").replaceChildren(
    Object.assign(el("option", null, "System default"), { value: "" }),
    ...mics.map((name) => Object.assign(el("option", null, name), { value: name, selected: name === stt.mic }))
  );
  if (stt.mode === "local") renderWhisper();
}

async function renderWhisper() {
  const list = await invoke("whisper_models");
  const box = $("whisper-list");
  box.replaceChildren();
  for (const m of list) {
    const row = el("div", "rowline");
    row.dataset.id = m.id;
    const info = el("div", "grow");
    info.append(el("div", "title", m.label), el("div", "sub", `${m.size_mb} MB`));
    const bar = el("div", "bar");
    bar.append(el("div"));
    bar.hidden = true;
    info.append(bar);
    row.append(info);
    if (m.installed) {
      const active = S.config.stt.local_model === m.id;
      const use = el("button", "btn" + (active ? " primary" : ""), active ? "In use" : "Use");
      use.addEventListener("click", () => { S.config.stt.local_model = m.id; save(); renderWhisper(); });
      const del = el("button", "btn ghost", "Remove");
      del.addEventListener("click", async () => { await invoke("delete_whisper", { id: m.id }); renderWhisper(); });
      row.append(use, del);
    } else {
      const get = el("button", "btn", "Download");
      get.addEventListener("click", async () => {
        get.disabled = true;
        get.textContent = "Downloading…";
        bar.hidden = false;
        try {
          await invoke("download_whisper", { id: m.id });
          S.config.stt.local_model = m.id;
          save();
        } catch (e) {
          toast(String(e));
        }
        renderWhisper();
      });
      row.append(get);
    }
    box.append(row);
  }
}

document.querySelectorAll("#stt-mode button").forEach((b) =>
  b.addEventListener("click", () => { S.config.stt.mode = b.dataset.v; save(); renderVoice(); })
);
$("stt-lang").addEventListener("input", (e) => { S.config.stt.language = e.target.value.trim().toLowerCase() || "auto"; save(); });
$("stt-model").addEventListener("input", (e) => { S.config.stt.api_model = e.target.value.trim(); save(); });
$("stt-prov").addEventListener("change", (e) => { S.config.stt.api_provider = e.target.value; save(); });
$("stt-mic").addEventListener("change", (e) => { S.config.stt.mic = e.target.value; save(); });
const micWave = Wave($("mic-wave"), 28);
listen("mic-level", ({ payload: level }) => (level < 0 ? micWave.reset() : micWave.push(level)));
$("mic-test").addEventListener("click", async () => {
  const out = $("mic-out"), btn = $("mic-test");
  await saveNow();
  try {
    await invoke("start_listening");
    btn.disabled = true;
    out.textContent = "Listening… say something";
    await new Promise((r) => setTimeout(r, 4000));
    out.textContent = "Transcribing…";
    out.textContent = "Heard: " + (await invoke("stop_listening"));
  } catch (e) {
    out.textContent = String(e);
  }
  btn.disabled = false;
});

listen("download", ({ payload: d }) => {
  const pct = d.total ? Math.round((d.done / d.total) * 100) : 0;
  if (d.kind === "whisper") {
    const fill = document.querySelector(`#whisper-list [data-id="${d.id}"] .bar > div`);
    if (fill) fill.style.width = pct + "%";
  } else {
    $("pull-bar").firstElementChild.style.width = pct + "%";
    msg("p-msg", d.total ? `${d.status} ${pct}%` : d.status);
  }
});

// ---- mobile control ---------------------------------------------------------

const REMOTE_TEXT = {
  off: "Off",
  signed_out: "Sign in to turn it on",
  connecting: "Connecting…",
  online: "On. This computer can be reached from your account.",
  offline: "Can't connect",
};

function showRemoteStatus(status) {
  const detail = status.detail ? ` · ${status.detail}` : "";
  $("remote-state").textContent = (REMOTE_TEXT[status.state] || status.state) + detail;
}

async function renderRemote() {
  const info = await invoke("remote_info");
  $("acct-out").hidden = info.signed_in;
  $("acct-in-panel").hidden = !info.signed_in;
  $("remote-server").value = S.config.remote.server;
  $("remote-on").checked = S.config.remote.enabled;
  $("acct-who").textContent = info.email;
  $("acct-plan").textContent = info.plan ? `Plan: ${info.plan}` : "Signed in";
  $("remote-url").textContent = `${info.site}/app`;
  showRemoteStatus(info.status);
}

async function refreshConfig() {
  S.config = (await invoke("get_state")).config;
}

// ---- connect with a code ------------------------------------------------------

let pairUrl = "";
function pairView(waiting) {
  $("pair-idle").hidden = waiting;
  $("pair-wait").hidden = !waiting;
}
$("pair-go").addEventListener("click", async () => {
  msg("pair-msg", "Asking for a code…");
  try {
    const pair = await invoke("pair_start");
    pairUrl = pair.url;
    $("pair-code").textContent = pair.code;
    $("pair-link").textContent = pair.url.split("?")[0].replace(/^https?:\/\//, "");
    $("pair-sub").textContent = "Waiting for you to confirm…";
    msg("pair-msg", "");
    pairView(true);
  } catch (e) {
    msg("pair-msg", String(e), "bad");
  }
});
$("pair-open").addEventListener("click", () => { if (pairUrl.startsWith("https://")) invoke("open_external", { url: pairUrl }); else invoke("pair_start").then((p) => { pairUrl = p.url; $("pair-code").textContent = p.code; }); });
$("pair-link").addEventListener("click", () => $("pair-open").click());
$("pair-stop").addEventListener("click", () => { invoke("pair_cancel"); pairView(false); });
listen("pair", async ({ payload }) => {
  pairView(false);
  if (payload.state === "connected") {
    msg("pair-msg", "");
    await refreshConfig();
    renderRemote();
    toast("Connected. Open nanodive.app on your phone to control this computer.");
  } else {
    msg("pair-msg", payload.message || "Could not connect. Try again.", "bad");
  }
});

$("acct-in").addEventListener("click", async () => {
  await saveNow();
  msg("acct-msg", "Signing in…");
  try {
    await invoke("account_sign_in", { email: $("acct-email").value, password: $("acct-pass").value });
    $("acct-pass").value = "";
    msg("acct-msg", "");
    await refreshConfig();
    renderRemote();
  } catch (e) {
    msg("acct-msg", String(e), "bad");
  }
});
$("acct-pass").addEventListener("keydown", (e) => { if (e.key === "Enter") $("acct-in").click(); });
$("acct-out-btn").addEventListener("click", async () => { await invoke("account_sign_out"); await refreshConfig(); renderRemote(); });
document.querySelectorAll("[data-site]").forEach((link) => link.addEventListener("click", () => invoke("open_site", { page: link.dataset.site }).catch((e) => toast(String(e)))));
$("remote-on").addEventListener("change", async (e) => { S.config.remote.enabled = e.target.checked; await saveNow(); renderRemote(); });
$("remote-server").addEventListener("change", async (e) => { S.config.remote.server = e.target.value.trim(); await saveNow(); renderRemote(); });
$("remote-copy").addEventListener("click", async () => {
  const text = $("remote-url").textContent;
  try {
    await navigator.clipboard.writeText(text);
    toast("Address copied");
  } catch {
    toast(text);
  }
});
listen("remote", ({ payload }) => showRemoteStatus(payload));

// ---- appearance -------------------------------------------------------------

function renderLook() {
  const ui = S.config.ui;
  $("ui-accent").value = ui.accent;
  $("ui-orb").value = ui.orb_size;
  $("ui-orb-label").textContent = `${ui.orb_size} points across`;
  $("ui-hide").checked = ui.hide_bubble;
  $("ui-steps").checked = ui.show_steps;
  $("ui-speak").checked = ui.speak;
  $("ui-ptr-color").value = ui.pointer_color;
  $("ui-ptr-size").value = ui.pointer_size;
  $("ui-ptr-label").textContent = `${ui.pointer_size} points`;
  document.querySelectorAll("#ui-ptr-style button").forEach((b) => b.classList.toggle("on", b.dataset.v === ui.pointer_style));
}

function previewPointer() {
  // The overlay reads the saved settings, so wait for the save to land.
  setTimeout(() => window.__TAURI__.event.emit("pointer", { x: screen.width / 2, y: screen.height * 0.4, action: "click" }), 650);
}

for (const [id, key, numeric] of [["ui-accent", "accent"], ["ui-orb", "orb_size", true], ["ui-ptr-color", "pointer_color"], ["ui-ptr-size", "pointer_size", true]]) {
  $(id).addEventListener("input", (e) => {
    S.config.ui[key] = numeric ? Number(e.target.value) : e.target.value;
    save();
    renderLook();
    if (key.startsWith("pointer")) previewPointer();
  });
}
$("ui-steps").addEventListener("change", (e) => { S.config.ui.show_steps = e.target.checked; save(); });
$("ui-speak").addEventListener("change", (e) => { S.config.ui.speak = e.target.checked; save(); });
$("ui-hide").addEventListener("change", (e) => {
  S.config.ui.hide_bubble = e.target.checked;
  save();
  if (e.target.checked) toast(`Hidden. ${prettyCombo(S.config.hotkeys.voice)} to talk, ${prettyCombo(S.config.hotkeys.toggle)} to show the bar.`);
});
document.querySelectorAll("#ui-ptr-style button").forEach((b) =>
  b.addEventListener("click", () => { S.config.ui.pointer_style = b.dataset.v; save(); renderLook(); previewPointer(); })
);
$("ui-ptr-test").addEventListener("click", () => window.__TAURI__.event.emit("pointer", { x: screen.width / 2, y: screen.height * 0.4, action: "click" }));

// ---- first-run setup --------------------------------------------------------

let obStep = 0;
let obSteps = [];

async function buildSetup() {
  const perms = await invoke("permissions");
  const steps = [
    { tab: "models", title: "Choose a model", text: "Pick a provider. Local ones are free and private; cloud ones need an API key, and the models load once you paste it. Press Test before moving on.",
      ok: () => { const p = spec(S.config.provider); return !!p && isReady(p); } },
    { tab: "voice", title: "Set up your voice", text: "Download a Whisper model (Base is a good start), choose your microphone, then record 4 seconds to check it hears you. Or turn voice off.",
      ok: async () => S.config.stt.mode !== "local" || (await invoke("whisper_models")).some((m) => m.installed && m.id === S.config.stt.local_model) },
    ...(perms.needed ? [{ tab: "permissions", title: "Grant permissions", text: "macOS needs your OK before Nanodive can see the screen and use the mouse and keyboard. Grant both, then use Test capture.",
      ok: async () => { const p = await invoke("permissions"); return p.screen && p.accessibility; } }] : []),
    { tab: "shortcuts", title: "Learn the shortcuts", text: "These work from any app. Change any that clash with something you already use.", ok: () => true },
    // Offered once, never required: the app works fully without an account.
    { tab: "remote", title: "Optional: use it from your phone", text: "Watch this computer and tell it what to do from your phone, free for 15 minutes a day. Click Connect to set it up, or just finish: Nanodive needs no account.", ok: () => true },
  ];
  obSteps = steps.map((step, i) => ({ ...step, title: `${i + 1}. ${step.title}` }));
}

async function renderSetup() {
  const step = obSteps[obStep];
  $("onboard").hidden = false;
  showTab(step.tab);
  $("ob-title").textContent = step.title;
  $("ob-text").textContent = step.text;
  $("ob-back").hidden = obStep === 0;
  $("ob-dots").replaceChildren(...obSteps.map((_, i) => el("i", i < obStep ? "done" : i === obStep ? "on" : "")));
  refreshSetupButton();
}

// "Do this later" becomes "Next" as soon as the step is done.
async function refreshSetupButton() {
  const done = await obSteps[obStep].ok();
  $("ob-next").textContent = obStep === obSteps.length - 1 ? "Finish" : done ? "Next" : "Do this later";
  $("ob-next").classList.toggle("primary", done);
}

async function startSetup() {
  await buildSetup();
  obStep = 0;
  renderSetup();
}

async function finishSetup() {
  $("onboard").hidden = true;
  S.config.onboarded = true;
  await saveNow();
  toast(`You're set. Press ${prettyCombo(S.config.hotkeys.toggle)} anywhere to start.`);
}

$("ob-next").addEventListener("click", () => { if (obStep >= obSteps.length - 1) return finishSetup(); obStep += 1; renderSetup(); });
$("ob-back").addEventListener("click", () => { obStep = Math.max(0, obStep - 1); renderSetup(); });
$("ob-skip").addEventListener("click", finishSetup);
// The bar can ask for a tab to be shown, for example from its hint about the phone.
listen("show-tab", ({ payload }) => showTab(payload));
$("redo-setup").addEventListener("click", startSetup);

// ---- updates ----------------------------------------------------------------

$("update-check").addEventListener("click", async () => {
  const status = $("update-status");
  $("update-install").hidden = true;
  status.textContent = "Checking…";
  try {
    const u = await invoke("check_update");
    if (u.newer) {
      status.textContent = `Version ${u.latest} is out. You have ${u.current}.`;
      $("update-install").textContent = u.can_install ? "Update now" : "Open the download page";
      $("update-install").hidden = false;
    } else {
      status.textContent = `You have the latest version (${u.current}).`;
    }
  } catch (e) {
    status.textContent = String(e);
  }
});
function showUpdateReady(latest) {
  $("nav-update").hidden = !latest;
  if (!latest) return;
  $("update-status").textContent = `Version ${latest} is ready. You have ${S.version}.`;
  $("update-install").textContent = S.os === "windows" ? "Open the download page" : "Update now";
  $("update-install").hidden = false;
}
listen("update-available", ({ payload }) => showUpdateReady(payload.latest));
$("auto-update").addEventListener("change", (e) => { S.config.auto_update_check = e.target.checked; save(); });

$("update-install").addEventListener("click", async () => {
  $("update-install").disabled = true;
  try { $("update-status").textContent = await invoke("install_update"); } catch (e) { $("update-status").textContent = String(e); $("update-install").disabled = false; }
});
setInterval(() => { if (!$("onboard").hidden && !document.hidden) refreshSetupButton(); }, 2500);

// ---- shortcuts --------------------------------------------------------------

const MAC = () => S.os === "macos";
const HOTKEYS = [
  ["toggle", "Show or hide the bar", "Brings the bar forward with the cursor in it, or hides it."],
  ["voice", "Talk", "Starts listening. Press it again to stop and run what you said."],
  ["stop", "Stop", "Stops the task that is running."],
];

function prettyKey(part) {
  const names = MAC()
    ? { Super: "⌘", Alt: "⌥", Ctrl: "⌃", Shift: "⇧" }
    : { Super: S.os === "windows" ? "Win" : "Super", Alt: "Alt", Ctrl: "Ctrl", Shift: "Shift" };
  if (names[part]) return names[part];
  return part.replace(/^Key/, "").replace(/^Digit/, "").replace(/^Arrow/, "").replace("Escape", "Esc");
}

function prettyCombo(combo) {
  return combo ? combo.split("+").map(prettyKey).join(MAC() ? " " : " + ") : "Not set";
}

function showHotkeyWarnings(warnings) {
  msg("hotkey-msg", (warnings || []).join(" "), warnings?.length ? "bad" : "");
}

function renderHotkeys() {
  $("mods-hint").textContent = MAC() ? "⌘ ⌥ ⌃" : "Ctrl, Alt or Win";
  const box = $("hotkey-list");
  box.replaceChildren();
  for (const [key, title, sub] of HOTKEYS) {
    const row = el("div", "rowline");
    const info = el("div", "grow");
    info.append(el("div", "title", title), el("div", "sub", sub));
    const field = el("button", "btn hotkey", prettyCombo(S.config.hotkeys[key]));
    const clear = el("button", "btn ghost", "Clear");
    field.addEventListener("click", () => recordHotkey(key, field));
    clear.addEventListener("click", async () => { S.config.hotkeys[key] = ""; await saveNow(); renderHotkeys(); });
    row.append(info, field, clear);
    box.append(row);
  }
}

// Waits for one key combination. The global shortcuts are switched off meanwhile,
// so pressing a current one records it instead of triggering it.
async function recordHotkey(key, field) {
  await invoke("hotkeys_pause", { paused: true });
  field.classList.add("recording");
  field.textContent = "Press keys… (Esc cancels)";
  const finish = async (combo) => {
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("blur", onBlur);
    if (combo) S.config.hotkeys[key] = combo;
    if (combo) await saveNow();
    showHotkeyWarnings(await invoke("hotkeys_pause", { paused: false }));
    renderHotkeys();
  };
  const onBlur = () => finish(null);
  const onKey = (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (["Shift", "Control", "Alt", "Meta"].includes(e.key)) return;
    const strong = e.ctrlKey || e.altKey || e.metaKey;
    if (e.code === "Escape" && !strong) return finish(null);
    if (!strong && !/^F\d+$/.test(e.code)) {
      field.textContent = "Add " + (MAC() ? "⌘, ⌥ or ⌃" : "Ctrl, Alt or Win");
      return;
    }
    const parts = [];
    if (e.ctrlKey) parts.push("Ctrl");
    if (e.altKey) parts.push("Alt");
    if (e.shiftKey) parts.push("Shift");
    if (e.metaKey) parts.push("Super");
    parts.push(e.code);
    finish(parts.join("+"));
  };
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("blur", onBlur);
}

// ---- permissions ------------------------------------------------------------

async function renderPermissions() {
  const p = await invoke("permissions");
  const box = $("perm-list");
  box.replaceChildren();
  if (!p.needed) {
    $("perm-lead").textContent = "This system does not ask for special permissions. On Linux with Wayland, screen capture and input depend on your desktop; X11 works out of the box.";
    box.hidden = true;
    return;
  }
  const rows = [
    ["screen", "Screen Recording", "Lets Nanodive see the screen.", p.screen],
    ["accessibility", "Accessibility", "Lets Nanodive click and type for you.", p.accessibility],
    ["microphone", "Microphone", "Asked the first time you use voice.", null],
  ];
  for (const [kind, title, sub, granted] of rows) {
    const row = el("div", "rowline");
    const info = el("div", "grow");
    info.append(el("div", "title", title), el("div", "sub", granted === null ? sub : `${sub} ${granted ? "Granted." : "Not granted yet."}`));
    const open = el("button", "btn", "Open System Settings");
    open.addEventListener("click", () => invoke("open_permission", { kind }));
    row.append(el("span", "dot" + (granted === null ? "" : granted ? " ok" : " bad")), info, open);
    box.append(row);
  }
  const row = el("div", "rowline");
  const info = el("div", "grow");
  info.append(el("div", "title", "Check"), el("div", "sub", "Takes one screenshot to confirm capture works."));
  const test = el("button", "btn", "Test capture");
  test.addEventListener("click", async () => {
    try { msg("perm-msg", await invoke("test_capture"), "ok"); } catch (e) { msg("perm-msg", String(e), "bad"); }
    renderPermissions();
  });
  row.append(el("span", "dot"), info, test);
  box.append(row);
}

// ---- general ----------------------------------------------------------------

function renderGeneral() {
  $("auto-update").checked = S.config.auto_update_check;
  invoke("update_status").then((u) => showUpdateReady(u.latest)).catch(() => {});
  $("dry-run").checked = S.config.dry_run;
  $("confirm-risky").checked = S.config.confirm_risky;
  $("background").checked = S.config.background;
  $("background-row").hidden = S.os !== "macos";
  $("pause-input").checked = S.config.pause_on_input;
  $("show-capture").checked = S.config.show_in_capture;
  $("max-steps").value = S.config.max_steps;
}
$("background").addEventListener("change", (e) => { S.config.background = e.target.checked; save(); });
$("confirm-risky").addEventListener("change", (e) => { S.config.confirm_risky = e.target.checked; save(); });
$("pause-input").addEventListener("change", (e) => { S.config.pause_on_input = e.target.checked; save(); });
$("dry-run").addEventListener("change", (e) => { S.config.dry_run = e.target.checked; save(); });
$("show-capture").addEventListener("change", (e) => { S.config.show_in_capture = e.target.checked; save(); });
$("max-steps").addEventListener("change", (e) => {
  S.config.max_steps = Math.min(60, Math.max(1, parseInt(e.target.value, 10) || 15));
  e.target.value = S.config.max_steps;
  save();
});

// ---- start ------------------------------------------------------------------

(async () => {
  S = await invoke("get_state");
  $("ver").textContent = `v${S.version} · ${S.os}`;
  renderProviders();
  renderProviderForm();
  if (S.config.provider) loadModels(true);
  renderVoice();
  renderGeneral();
  if (!S.config.onboarded) startSetup();
  else if (S.start_tab && $("tab-" + S.start_tab)) showTab(S.start_tab);
})();


// ---- an icon on every button -------------------------------------------------
// Buttons are made in many places, so icons are added in one: each button gets
// the icon that matches what it says.
const BUTTON_ICONS = [
  [/update now|check for updates/i, '<path d="M20 11a8 8 0 10-2.300 6M20 4v7h-7"/>'],
  [/download|pull/i, '<path d="M12 4v12M6 11l6 6 6-6M5 21h14"/>'],
  [/remove|delete|clear/i, '<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6"/>'],
  [/^connect$/i, '<path d="M9 15l6-6M10 6l1-1a5 5 0 017 7l-1 1M14 18l-1 1a5 5 0 01-7-7l1-1"/>'],
  [/open the page/i, '<path d="M14 4h6v6M20 4l-9 9M18 14v6H4V6h6"/>'],
  [/cancel/i, '<path d="M6 6l12 12M18 6L6 18"/>'],
  [/sign in/i, '<path d="M14 4h5v16h-5M3 12h11M10 8l4 4-4 4"/>'],
  [/sign out/i, '<path d="M10 4H5v16h5M21 12H10M17 8l4 4-4 4"/>'],
  [/refresh|again|retry/i, '<path d="M20 11a8 8 0 10-2.300 6M20 4v7h-7"/>'],
  [/copy/i, '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V5a1 1 0 011-1h10"/>'],
  [/record|listen/i, '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0014 0M12 18v3"/>'],
  [/test capture|show it|preview/i, '<path d="M2 12s3.500-7 10-7 10 7 10 7-3.500 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>'],
  [/^test/i, '<path d="M13 2L4 14h7l-1 8 9-12h-7z"/>'],
  [/run setup|start/i, '<path d="M6 4l14 8-14 8z"/>'],
  [/get a key/i, '<circle cx="8" cy="15" r="4"/><path d="M11 12l9-9M16 7l3 3"/>'],
  [/open the folder/i, '<path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z"/>'],
  [/system settings|open/i, '<path d="M14 4h6v6M20 4l-9 9M18 14v6H4V6h6"/>'],
  [/next|continue|done|finish/i, '<path d="M5 12h14M13 6l6 6-6 6"/>'],
  [/back/i, '<path d="M19 12H5M11 6l-6 6 6 6"/>'],
  [/skip/i, '<path d="M5 5l8 7-8 7zM18 5v14"/>'],
  [/in use|saved/i, '<path d="M5 12l5 5 9-10"/>'],
];
function iconize(button) {
  if (button.querySelector("svg")) return;
  const label = button.textContent.trim();
  const match = BUTTON_ICONS.find(([test]) => test.test(label));
  if (!match) return;
  button.insertAdjacentHTML("afterbegin", `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${match[1]}</svg>`);
}
const iconizeAll = () => document.querySelectorAll("button.btn").forEach(iconize);
new MutationObserver(iconizeAll).observe(document.body, { childList: true, subtree: true, characterData: true });
iconizeAll();
