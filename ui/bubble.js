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

// ---- voice ------------------------------------------------------------------
// The microphone closes by itself when you stop talking. In hands-free mode
// it opens again at once, so the next request can follow without a click,
// even while the last one is still being carried out.

let handsFree = false;      // the setting
let handsOn = false;        // a hands-free session is running
let speaking = false;       // speech has started in this recording
let queued = null;          // said while busy: runs next
// Wake word: the microphone is always open, and speech is acted on only when
// it starts with the name, or follows shortly after a request.
let wake = false;           // the setting (needs speech recognition on this computer)
let awakeUntil = 0;         // until then, follow-ups need no name
const FOLLOW_UP_MS = 25000;
const WAKE = /^[\s,.!]*(?:(?:hey|hi|hay|ok|okay|yo)[\s,.!]+)?(?:nano[\s-]*(?:dive|dyve|die|dives|drive|dave|dev|dyv)|nanno[\s-]*dive|nana[\s-]*dive|neno[\s-]*dive|mano[\s-]*dive)\b[\s,.!?:-]*/i;

/// What to do with something heard in wake mode: the request to run, "" for
/// just the name, or null when it was not meant for Nanodive.
function addressed(text) {
  const named = WAKE.exec(text);
  if (named) return text.slice(named[0].length).trim();
  // Without the name, only something that sounds like an instruction counts,
  // and only shortly after the last one. Ordinary talk in the room is ignored.
  return (Date.now() < awakeUntil || busy) && COMMAND.test(text) ? text : null;
}
const COMMAND = /^[\s,.!]*(?:(?:ok|okay|now|then|and|next|so|please|also|again|alright|all right)[\s,.!]+)*(?:go|open|search|google|find|look|click|tap|press|select|choose|scroll|type|write|enter|fill|put|show|close|play|pause|stop|cancel|wait|start|run|copy|paste|delete|remove|send|reply|create|make|add|save|download|upload|switch|move|drag|zoom|refresh|reload|back|forward|visit|take|read|tell|check|log|sign|submit|undo|redo|new|next|previous|yes|no)\b/i;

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
  if (idle && !again) { shell.classList.add("busy"); caption("Transcribing", "working"); }
  let text = "";
  try {
    text = (await invoke("stop_listening", { reopen: again })).trim();
  } catch (e) {
    // In a hands-free session a recording with nothing in it is not worth a message.
    if (!again) { shell.classList.remove("busy"); return showError(String(e)); }
  }
  if (idle && !again) { shell.classList.remove("busy"); if (!busy) caption(""); }
  if (!text || JUNK.test(text)) return;
  if (wakeOn()) {
    const request = addressed(text);
    if (request === null) return;               // someone talking, but not to us
    awakeUntil = Date.now() + FOLLOW_UP_MS;
    setArmed();
    if (!request) { caption("Yes?", "done", 6000); say("Yes?", 6000); return; }
    text = request;
  }
  if (!busy) return submit(text);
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

/// In wake mode the orb looks calm while it waits for its name, and
/// "listening" only while it is actually taking requests.
function setArmed() {
  const waiting = wakeOn() && Date.now() >= awakeUntil && !speaking;
  shell.classList.toggle("armed", waiting);
  emit("wake", { armed: waiting });
  if (wakeOn()) q.placeholder = waiting ? 'Say "Hey Nanodive"…' : "Listening… just talk";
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
  if (wake) awakeUntil = Date.now() + FOLLOW_UP_MS;
  if (!busy) clearAll();
  startListening();
}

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
  if (wakeOn()) { awakeUntil = Date.now() + FOLLOW_UP_MS; setArmed(); }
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
      add(el("div", "card error", ev.message));
      caption(ev.message, "error");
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
  handsFree = state.config.stt.hands_free;
  wake = state.config.stt.wake && state.config.stt.mode === "local";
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
$("gear").addEventListener("click", () => invoke("open_settings"));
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
  handsFree = state.config.stt.hands_free;
  wake = state.config.stt.wake && state.config.stt.mode === "local";
  showSteps = state.config.ui.show_steps;
  applyAccent(state.config.ui);
  setMini(state.config.bubble.mini);
  armWake();
  // During first-run setup the Settings window does the talking.
  if (state.config.onboarded) needsSetup();
});
