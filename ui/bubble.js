// The floating bar: type or speak a task, watch the steps appear underneath.
// It can collapse to a single round button that records your voice.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const appWindow = window.__TAURI__.window.getCurrentWindow();

const $ = (id) => document.getElementById(id);
const shell = $("shell"), feed = $("feed"), q = $("q");
const IDLE_HINT = "Tell Nanodive what to do…";
let busy = false, listening = false, statusCard = null;
let mini = false, wasMini = false, backToMini = null, stepCount = 0;
// With "hide the bar" on, the window only appears to show a result or a problem.
let hiddenMode = false, hideAgain = null;
const waves = [Wave($("mini-wave"), 5), Wave($("bar-wave"), 18)];

function el(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text != null) node.textContent = text;
  return node;
}

// ---- layout: bar or round button --------------------------------------------

function layout() {
  invoke("bubble_layout", { mini, height: shell.offsetHeight + 16 });
}

function setMini(on) {
  clearTimeout(backToMini);
  mini = on;
  document.body.classList.toggle("mini", on);
  $("mini").hidden = !on;
  $("bar").hidden = on;
  feed.hidden = on || !feed.childElementCount;
  layout();
  if (!on) q.focus();
}

/// Opens the bar to show something, then folds it away again if it was folded before.
function reveal(ms) {
  if (hiddenMode) {
    invoke("show_bubble");
    clearTimeout(hideAgain);
    if (ms) hideAgain = setTimeout(() => { if (!busy && !listening) invoke("hide_bubble"); }, ms);
  }
  if (!mini) return;
  setMini(false);
  wasMini = true;
  if (ms) backToMini = setTimeout(() => { if (!busy && !listening && !shell.matches(":hover")) setMini(true); }, ms);
}

// ---- feed -------------------------------------------------------------------

function add(node) {
  feed.hidden = mini;
  feed.append(node);
  feed.scrollTop = feed.scrollHeight;
  return node;
}

function clearFeed() {
  feed.replaceChildren();
  feed.classList.remove("all");
  feed.hidden = true;
  statusCard = null;
  stepCount = 0;
}

function setStatus(text) {
  if (!text) { statusCard?.remove(); statusCard = null; return; }
  if (!statusCard) statusCard = el("div", "card status");
  statusCard.textContent = text;
  add(statusCard);
}

function addStep(ev) {
  // Only the newest step stays open; the rest fold behind a counter.
  feed.querySelectorAll(".step").forEach((s) => s.classList.add("old"));
  stepCount += 1;
  let toggle = $("steps-toggle");
  if (stepCount > 1) {
    if (!toggle) {
      toggle = el("button");
      toggle.id = "steps-toggle";
      toggle.addEventListener("click", () => { feed.classList.toggle("all"); renderToggle(); });
      feed.querySelector(".task")?.after(toggle);
    }
    renderToggle();
  }
  const card = el("div", "card step");
  const body = el("div");
  body.append(el("b", null, ev.label));
  if (ev.thought) body.append(el("small", null, ev.thought));
  card.append(el("span", "n", ev.instant ? "⚡" : String(ev.n)), body);
  add(card);
}

function renderToggle() {
  const toggle = $("steps-toggle");
  if (toggle) toggle.textContent = feed.classList.contains("all") ? "Hide earlier steps" : `Show ${stepCount - 1} earlier step${stepCount > 2 ? "s" : ""}`;
}

function setBusy(on) {
  busy = on;
  shell.classList.toggle("busy", on);
  $("stop").hidden = !on;
  $("mic").hidden = on;
}

function showError(message) {
  setStatus("");
  add(el("div", "card error", message));
  reveal(9000);
}

// ---- running tasks ----------------------------------------------------------

async function submit(text) {
  text = (text ?? q.value).trim();
  if (!text || busy) return;
  q.value = "";
  try {
    await invoke("run_task", { text });
  } catch (e) {
    showError(String(e));
  }
}

async function toggleMic() {
  if (busy) return;
  if (!listening) {
    try {
      await invoke("start_listening");
      listening = true;
      shell.classList.add("listening");
      q.placeholder = "Listening… click the mic or press Enter when done";
    } catch (e) {
      clearFeed();
      showError(String(e));
    }
    return;
  }
  listening = false;
  shell.classList.remove("listening");
  q.placeholder = IDLE_HINT;
  clearFeed();
  shell.classList.add("busy");
  setStatus("Transcribing");
  try {
    const text = await invoke("stop_listening");
    setStatus("");
    shell.classList.remove("busy");
    await submit(text);
  } catch (e) {
    shell.classList.remove("busy");
    showError(String(e));
  }
}

async function needsSetup() {
  const state = await invoke("get_state");
  if (state.config.provider) return;
  clearFeed();
  const card = el("div", "card", "Pick a model to get started. Local models (Ollama, LM Studio) and cloud providers both work.");
  const row = el("div", "row");
  const open = el("button", "btn primary", "Choose a model");
  open.addEventListener("click", () => invoke("open_settings"));
  row.append(open);
  card.append(row);
  add(card);
  reveal(0);
}

listen("agent", ({ payload: ev }) => {
  switch (ev.kind) {
    case "start": {
      clearTimeout(backToMini);
      clearFeed();
      setBusy(true);
      const card = el("div", "card task", ev.task);
      if (ev.source === "remote") card.prepend(el("small", null, "From your phone"));
      add(card);
      setStatus("Starting");
      break;
    }
    case "status":
      setStatus(ev.state === "looking" ? "Looking at the screen" : "Thinking");
      break;
    case "step":
      setStatus("");
      addStep(ev);
      break;
    case "note":
      setStatus("");
      add(el("div", "card error", ev.message));
      break;
    case "done":
      setBusy(false);
      setStatus("");
      add(el("div", "card done", ev.message));
      reveal(9000);
      break;
    case "error":
      setBusy(false);
      showError(ev.message);
      break;
  }
});

listen("remote", ({ payload }) => { $("live").hidden = payload.state !== "online"; });
listen("config", async () => {
  if (!busy && !feed.querySelector(".task")) clearFeed();
  const state = await invoke("get_state");
  hiddenMode = state.config.ui.hide_bubble;
  applyAccent(state.config.ui);
  layout();
  needsSetup();
});
listen("focus-input", () => { if (mini) setMini(false); q.focus(); });
listen("hotkey-voice", toggleMic);
listen("mic-level", ({ payload: level }) => waves.forEach((w) => (level < 0 ? w.reset() : w.push(level))));

// ---- controls ---------------------------------------------------------------

q.addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); listening ? toggleMic() : submit(); }
});
document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  if (busy) invoke("stop_task");
  else if (listening) toggleMic();
  else if (!feed.hidden) { clearFeed(); if (wasMini) setMini(true); }
  else setMini(true);
});
$("mic").addEventListener("click", toggleMic);
$("stop").addEventListener("click", () => invoke("stop_task"));
$("gear").addEventListener("click", () => invoke("open_settings"));
$("orb").addEventListener("click", () => { wasMini = false; setMini(true); });
$("mini-open").addEventListener("click", () => { wasMini = false; setMini(false); });

// The round button: a click talks, a drag moves the window.
{
  const orb = $("mini-orb");
  let down = null, dragged = false;
  orb.addEventListener("pointerdown", (e) => { down = { x: e.screenX, y: e.screenY }; dragged = false; });
  orb.addEventListener("pointermove", (e) => {
    if (!down || dragged) return;
    if (Math.hypot(e.screenX - down.x, e.screenY - down.y) > 4) { dragged = true; down = null; appWindow.startDragging(); }
  });
  orb.addEventListener("pointerup", () => { down = null; });
  orb.addEventListener("click", () => { if (dragged) return; busy ? invoke("stop_task") : toggleMic(); });
  orb.addEventListener("contextmenu", (e) => { e.preventDefault(); setMini(false); });
}

// The window follows the content height; its place and width are remembered.
new ResizeObserver(layout).observe(shell);
let geometryTimer = null;
const rememberGeometry = () => { clearTimeout(geometryTimer); geometryTimer = setTimeout(() => invoke("bubble_moved"), 500); };
appWindow.onMoved(rememberGeometry);
window.addEventListener("resize", rememberGeometry);

invoke("remote_info").then((info) => { $("live").hidden = info.status.state !== "online"; });
invoke("get_state").then((state) => {
  hiddenMode = state.config.ui.hide_bubble;
  applyAccent(state.config.ui);
  setMini(state.config.bubble.mini);
  // During first-run setup the Settings window does the talking.
  if (state.config.onboarded) needsSetup();
});
