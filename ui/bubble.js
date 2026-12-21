// The floating bar: type or speak a task. One quiet line shows what is
// happening and then the answer; the full list of steps opens on request.
// It can collapse to a single round button that records your voice.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const appWindow = window.__TAURI__.window.getCurrentWindow();

const $ = (id) => document.getElementById(id);
const { emit } = window.__TAURI__.event;
const shell = $("shell"), feed = $("feed"), q = $("q"), cap = $("caption");
const IDLE_HINT = "Tell Nanodive what to do…";
let busy = false, listening = false;
let mini = false, stepCount = 0;
// The bar stays quiet: one line says what is happening, then the answer.
// The full list of steps opens only when asked for.
let showSteps = false, expanded = false, capTimer = null, stateTimer = null;
// With "hide the bar" on, the window stays away; the pill on the overlay speaks instead.
let hiddenMode = false;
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

function render() {
  feed.hidden = mini || !feed.childElementCount || !(showSteps || expanded);
  cap.hidden = mini || !$("caption-text").textContent;
  cap.classList.toggle("open", !feed.hidden);
  $("caption-more").hidden = showSteps || stepCount === 0;
  $("caption-more").title = feed.hidden ? "Show the steps" : "Hide the steps";
  layout();
}

function setMini(on) {
  mini = on;
  document.body.classList.toggle("mini", on);
  $("mini").hidden = !on;
  $("bar").hidden = on;
  emit("bubble-mini", on);
  render();
  if (!on) q.focus();
}

/// Brings the bar on screen, for the rare thing that needs a click.
function reveal() {
  if (hiddenMode) invoke("show_bubble");
  if (mini) setMini(false);
}

// ---- the status line and the round button's state ---------------------------

/// kind: "working", "done" or "error". With ms, the line clears itself.
function caption(text, kind, ms) {
  clearTimeout(capTimer);
  $("caption-text").textContent = text || "";
  cap.className = kind || "";
  render();
  if (!text || !ms) return;
  const clear = () => {
    // Not while the pointer is on it or the steps are open: someone is reading.
    if (shell.matches(":hover") || expanded) { capTimer = setTimeout(clear, 3000); return; }
    if (!busy) clearAll();
  };
  capTimer = setTimeout(clear, ms);
}

/// state: "thinking", "acting", "done", "error" or "" for idle.
function setState(state, ms) {
  clearTimeout(stateTimer);
  for (const name of ["thinking", "acting", "done", "error", "paused"]) shell.classList.toggle("state-" + name, name === state);
  if (ms) stateTimer = setTimeout(() => setState(""), ms);
}

// ---- questions: the countdown before a risky action, and the pause ----------

const RISK = { send: "Sending", delete: "Deleting", pay: "Paying", password: "Entering a password" };
let asking = null, askTimer = null, foldAfterAsk = false, hideAfterAsk = false;

/// Shows a question with two buttons on the status line. The bar comes on
/// screen for it even when folded or hidden, because it needs a click.
function ask(kind, text, no, yes) {
  endAsk(false);
  asking = kind;
  if (kind === "confirm" || hiddenMode) {
    hideAfterAsk = hiddenMode;
    foldAfterAsk = mini;
    reveal();
  }
  $("act-no").textContent = no;
  $("act-yes").textContent = yes;
  $("caption-actions").hidden = false;
  caption(text, "ask");
}

function endAsk(restore = true) {
  clearInterval(askTimer);
  if (!asking) return;
  asking = null;
  $("caption-actions").hidden = true;
  if (restore && foldAfterAsk) setMini(true);
  if (restore && hideAfterAsk) invoke("hide_bubble");
  foldAfterAsk = hideAfterAsk = false;
}

function answer(go) {
  if (!asking) return;
  if (asking === "tip") {
    // A suggestion, not a question for the task: open the phone setup, or drop it.
    endAsk();
    clearAll();
    if (go) invoke("open_settings").then(() => setTimeout(() => emit("show-tab", "remote"), 400));
    return;
  }
  endAsk();
  invoke("decide", { go });
}

const readTime = (text) => Math.min(20000, 7000 + text.length * 60);

// ---- the list of steps ------------------------------------------------------

function add(node) {
  feed.append(node);
  render();
  feed.scrollTop = feed.scrollHeight;
  return node;
}

function clearAll() {
  clearTimeout(capTimer);
  feed.replaceChildren();
  feed.classList.remove("all");
  stepCount = 0;
  expanded = false;
  $("caption-text").textContent = "";
  render();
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
  // How long the model took for this reply, and how many actions it covered.
  if (ev.ms) body.append(el("small", "ms", `${(ev.ms.think / 1000).toFixed(1)} s thinking` + (ev.ms.batch > 1 ? ` · ${ev.ms.batch} actions in one go` : "")));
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
  setState("error", 4000);
  caption(message, "error", 12000);
}

// ---- running tasks ----------------------------------------------------------

async function submit(text, ambient = false) {
  text = (text ?? q.value).trim();
  if (!text || busy) return;
  q.value = "";
  try {
    await invoke("run_task", { text, ambient });
  } catch (e) {
    showError(String(e));
  }
}

// ---- voice ------------------------------------------------------------------
// The microphone closes by itself when you stop talking. In hands-free mode
// it opens again at once, so the next request can follow without a click,
// even while the last one is still being carried out.

let handsFree = false;      // the setting
let handsOn = false;        // a hands-free session is running
let speaking = false;       // speech has started in this recording
let queued = null;          // said while busy: runs next
// Wake phrase: the microphone is always open, and speech is acted on when it
// starts with a phrase the user chose (in any language), or follows shortly
// after a request. Nothing here knows any language: no word lists.
let wake = false;           // the microphone mode is "wake" (needs recognition on this computer)
let phrases = [];           // the user's wake phrases, simplified for comparing
let followMs = 25000;       // after a request, the next one needs no phrase for this long
let awakeUntil = 0;

/// Letters and digits only, lower case, accents removed: "Hé, Nanodive!" -> "henanodive".
const plain = (text) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

/// How many single-character edits turn one string into the other.
function distance(a, b) {
  let row = Array.from({ length: b.length + 1 }, (_, i) => i);
  for (let i = 1; i <= a.length; i++) {
    let prev = row[0];
    row[0] = i;
    for (let j = 1; j <= b.length; j++) {
      const keep = row[j];
      row[j] = Math.min(row[j] + 1, row[j - 1] + 1, prev + (a[i - 1] === b[j - 1] ? 0 : 1));
      prev = keep;
    }
  }
  return row[b.length];
}

/// If the text starts with a wake phrase, give or take how speech recognition
/// spells it, returns what follows the phrase. Otherwise null.
function afterWakePhrase(text) {
  const words = text.trim().split(/\s+/);
  let best = null;
  for (const phrase of phrases) {
    // A phrase may be heard as fewer or more words than it was typed in.
    for (let n = 1; n <= Math.min(words.length, 6); n++) {
      const start = plain(words.slice(0, n).join(""));
      if (!start) continue;
      const off = distance(start, phrase);
      const allowed = Math.max(1, Math.floor(phrase.length * 0.3));
      if (off <= allowed && (!best || off < best.off)) best = { off, n };
    }
  }
  return best ? words.slice(best.n).join(" ").replace(/^[\s,.:;!?،。-]+/u, "") : null;
}

/// What to do with something heard in wake mode: { request, named }, or null
/// when it was not meant for Nanodive.
function addressed(text) {
  const rest = afterWakePhrase(text);
  if (rest !== null) return { request: rest, named: true };
  // No phrase: only shortly after a request, and then the model itself
  // decides whether this was an instruction or just talk in the room.
  return Date.now() < awakeUntil || busy ? { request: text, named: false } : null;
}

function say(text, ms) { emit("pill", { text, ms }); }
// What speech recognition makes of a silent or noisy recording.
const JUNK = /^[\s\W]*(\[[^\]]*\]|\([^)]*\)|you|thank you|thanks for watching|bye)?[\s\W]*$/i;
const STOP_WORDS = /^(stop|stop it|cancel|cancel that|never ?mind|wait)[.!]?$/i;

async function startListening() {
  if (listening) return true;
  try {
    await invoke("start_listening");
  } catch (e) {
    handsOn = false;
    showError(String(e));
    return false;
  }
  listening = true;
  speaking = false;
  shell.classList.add("listening");
  q.placeholder = handsOn ? "Listening… just talk. Click the mic to stop." : "Listening… it sends when you stop talking";
  return true;
}

function closeMic() {
  listening = false;
  speaking = false;
  shell.classList.remove("listening");
  q.placeholder = IDLE_HINT;
}

/// Ends the recording, turns it into text and acts on it. In a hands-free
/// session the microphone is open again before the text is ready.
async function finishListening() {
  if (!listening) return;
  const again = handsOn;
  if (!again) closeMic();
  speaking = false;
  const idle = !busy;
  // The words read while they were spoken stay up; the final text replaces them.
  if (idle && !again) { shell.classList.add("busy"); if (!liveText) caption("Transcribing", "working"); }
  liveText = "";
  let text = "";
  try {
    text = (await invoke("stop_listening", { reopen: again })).trim();
  } catch (e) {
    // In a hands-free session a recording with nothing in it is not worth a message.
    if (!again) { shell.classList.remove("busy"); return showError(String(e)); }
  }
  if (idle && !again) { shell.classList.remove("busy"); if (!busy) caption(""); }
  else if (cap.className === "hearing") caption("");
  if (!text || JUNK.test(text)) return;
  // Anything from an open microphone that was not addressed by name is
  // "ambient": the model may decide it was not an instruction and ignore it.
  let ambient = handsOn;
  if (wakeOn()) {
    const heard = addressed(text);
    if (heard === null) return;                 // someone talking, but not to us
    awakeUntil = Date.now() + followMs;
    setArmed();
    if (!heard.request) { caption("…", "done", 6000); say("…", 6000); return; }
    text = heard.request;
    ambient = !heard.named;
  }
  if (!busy) return submit(text, ambient);
  // Said while a task is running: "stop" stops it, anything else goes next.
  if (STOP_WORDS.test(text)) return invoke("stop_task");
  queued = text;
  toastNext(text);
}

function toastNext(text) {
  $("caption-text").textContent = `Next: ${text}`;
  render();
}

const wakeOn = () => wake && handsOn;
let phraseShown = "Hey Nanodive";

/// Reads the microphone settings.
function loadVoice(stt) {
  const local = stt.mode === "local";
  handsFree = stt.listen === "always";
  // An always-open microphone with a wake phrase is only offered when speech
  // is recognised on this computer, so that nothing overheard leaves it.
  wake = stt.listen === "wake" && local;
  const typed = (stt.wake_phrases || "").split(/[,\n]/).map((p) => p.trim()).filter(Boolean);
  phraseShown = typed[0] || "Hey Nanodive";
  phrases = typed.map(plain).filter((p) => p.length >= 3);
  followMs = (stt.follow_seconds ?? 25) * 1000;
}

/// In wake mode the orb looks calm while it waits for its name, and
/// "listening" only while it is actually taking requests.
function setArmed() {
  const waiting = wakeOn() && Date.now() >= awakeUntil && !speaking;
  shell.classList.toggle("armed", waiting);
  emit("wake", { armed: waiting });
  if (wakeOn()) q.placeholder = waiting ? `Say "${phraseShown}"…` : "Listening… just talk";
}
setInterval(() => { if (wakeOn()) setArmed(); }, 2000);

/// Starts listening for the name, when the setting is on.
function armWake() {
  if (!wake || listening) return;
  handsOn = true;
  startListening().then(setArmed);
}

/// The mic button and the voice shortcut.
async function toggleMic() {
  if (listening) {
    handsOn = false;
    shell.classList.remove("armed");
    emit("wake", { armed: false });
    if (speaking) return finishListening();
    closeMic();
    invoke("cancel_listening");
    return;
  }
  if (busy && !handsFree && !wake) return;
  handsOn = handsFree || wake;
  // Pressing the button or the shortcut is as good as saying the name.
  if (wake) awakeUntil = Date.now() + Math.max(followMs, 15000);
  if (!busy) clearAll();
  startListening();
}

/// The words so far, read while they are spoken.
let liveText = "";
listen("hearing", ({ payload: text }) => {
  text = String(text || "").trim();
  // Not while a task is reporting its progress, and not overheard talk while
  // the wake phrase has not been said.
  if (!listening || busy || !text || JUNK.test(text)) return;
  if (wakeOn() && Date.now() >= awakeUntil && !addressed(text)) return;
  liveText = text;
  caption(text, "hearing");
  if (mini) say(text, 2500);
});

listen("voice", ({ payload }) => {
  if (!listening) return;
  if (payload === "started") { speaking = true; if (wakeOn()) setArmed(); }
  else if (payload === "ended") finishListening();
  else if (payload === "idle") {
    if (handsOn) {
      // Drop the silence recorded so far and keep waiting. The microphone
      // stays open, so the start of the next sentence is not lost.
      invoke("forget_listening");
    } else {
      closeMic();
      invoke("cancel_listening");
      caption("I didn't hear anything.", "error", 4000);
    }
  }
});

async function needsSetup() {
  const state = await invoke("get_state");
  if (state.config.provider) return;
  clearAll();
  const card = el("div", "card", "Pick a model to get started. Local models (Ollama, LM Studio) and cloud providers both work.");
  const row = el("div", "row");
  const open = el("button", "btn primary", "Choose a model");
  open.addEventListener("click", () => invoke("open_settings"));
  row.append(open);
  card.append(row);
  expanded = true;
  add(card);
  reveal();
}

function stayAwake() {
  // After a request, the next one can follow without the name.
  if (wakeOn()) { awakeUntil = Date.now() + followMs; setArmed(); }
}

function runQueued() {
  if (!queued) return;
  const text = queued;
  queued = null;
  setTimeout(() => submit(text), 60);
}

listen("agent", ({ payload: ev }) => {
  switch (ev.kind) {
    case "start": {
      clearAll();
      setBusy(true);
      setState("thinking");
      const card = el("div", "card task", ev.task);
      if (ev.source === "remote") card.prepend(el("small", null, "From your phone"));
      add(card);
      caption("Starting", "working");
      break;
    }
    case "confirm": {
      let left = ev.seconds;
      const what = ev.thought || ev.label;
      const line = () => `${RISK[ev.risk] || "Acting"} in ${left}s: ${what}`;
      setState("paused");
      ask("confirm", line(), "Cancel", "Now");
      askTimer = setInterval(() => { left -= 1; if (left > 0 && asking) $("caption-text").textContent = line(); else clearInterval(askTimer); }, 1000);
      break;
    }
    case "paused":
      setState("paused");
      ask("paused", mini ? "" : "Paused: you are using the mouse.", "Stop", "Continue");
      break;
    case "status":
      endAsk();
      setState("thinking");
      caption(ev.state === "looking" ? "Looking at the screen" : "Thinking", "working");
      break;
    case "step":
      endAsk();
      setState("acting");
      addStep(ev);
      caption(ev.label, "working");
      break;
    case "note":
      add(el("div", ev.tone === "info" ? "card done" : "card error", ev.message));
      caption(ev.message, ev.tone === "info" ? "working" : "error");
      break;
    case "ignored":
      // Overheard, and not meant for Nanodive: leave no trace.
      endAsk();
      setBusy(false);
      setState("");
      clearAll();
      say("", 1);
      break;
    case "done":
      endAsk();
      setBusy(false);
      setState("done", 3000);
      add(el("div", "card done", ev.message));
      if (ev.seconds != null && stepCount) add(el("div", "card status plain", `${stepCount} action${stepCount === 1 ? "" : "s"} in ${ev.seconds} s`));
      caption(ev.message, "done", readTime(ev.message));
      stayAwake();
      runQueued();
      // Once only, and only when the bar is on screen: it never pops up for this.
      if (ev.tip === "phone" && !mini && !hiddenMode && !queued) {
        setTimeout(() => {
          if (busy || asking) return;
          invoke("tip_seen");
          ask("tip", "Tip: you can watch and steer this computer from your phone. Free, and optional.", "No thanks", "Set it up");
        }, readTime(ev.message) / 2);
      }
      break;
    case "error":
      endAsk();
      setBusy(false);
      add(el("div", "card error", ev.message));
      showError(ev.message);
      runQueued();
      break;
  }
});

listen("remote", ({ payload }) => { $("live").hidden = payload.state !== "online"; });
listen("config", async () => {
  const state = await invoke("get_state");
  hiddenMode = state.config.ui.hide_bubble;
  loadVoice(state.config.stt);
  showSteps = state.config.ui.show_steps;
  applyAccent(state.config.ui);
  render();
  needsSetup();
  if (wake) armWake();
  else if (handsOn && !handsFree) { handsOn = false; if (listening && !speaking) { closeMic(); invoke("cancel_listening"); } shell.classList.remove("armed"); emit("wake", { armed: false }); }
});
listen("focus-input", () => { if (mini) setMini(false); q.focus(); });
listen("hotkey-voice", toggleMic);
listen("mic-level", ({ payload: level }) => waves.forEach((w) => (level < 0 ? w.reset() : w.push(level))));

// ---- controls ---------------------------------------------------------------

q.addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); asking ? answer(true) : listening ? toggleMic() : submit(); }
});
document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  if (busy) invoke("stop_task");
  else if (listening) toggleMic();
  else if (!cap.hidden || !feed.hidden) clearAll();
  else setMini(true);
});
$("act-no").addEventListener("click", () => answer(false));
$("act-yes").addEventListener("click", () => answer(true));
$("caption-more").addEventListener("click", () => { expanded = feed.hidden; render(); });
$("caption-close").addEventListener("click", () => { if (!busy) clearAll(); else { expanded = false; render(); } });
$("mic").addEventListener("click", toggleMic);
$("stop").addEventListener("click", () => invoke("stop_task"));
// A new version: a red dot on the round button and on the gear.
let updateReady = null;
function showUpdate(latest) {
  updateReady = latest;
  $("mini-update").hidden = $("gear-update").hidden = !latest;
  $("gear").title = latest ? `Nanodive ${latest} is ready: click to update` : "Settings";
}
listen("update-available", ({ payload }) => showUpdate(payload.latest));
invoke("update_status").then((u) => { if (u.latest) showUpdate(u.latest); }).catch(() => {});
$("mini-update").addEventListener("click", (e) => { e.stopPropagation(); invoke("open_update"); });
$("gear").addEventListener("click", () => invoke(updateReady ? "open_update" : "open_settings"));
$("orb").addEventListener("click", () => setMini(true));
$("mini-open").addEventListener("click", () => setMini(false));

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
  // While paused, a click on the round button means "continue".
  orb.addEventListener("click", () => { if (dragged) return; asking === "paused" ? answer(true) : busy ? invoke("stop_task") : toggleMic(); });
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
  loadVoice(state.config.stt);
  showSteps = state.config.ui.show_steps;
  applyAccent(state.config.ui);
  setMini(state.config.bubble.mini);
  armWake();
  // During first-run setup the Settings window does the talking.
  if (state.config.onboarded) needsSetup();
});
