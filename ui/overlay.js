// A see-through layer over the screen. It marks where Nanodive is about to
// act and, when the bar is hidden, shows a small status pill instead.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const ptr = document.getElementById("ptr");
const pill = document.getElementById("pill");
const pillText = document.getElementById("pill-text");
const wave = Wave(document.getElementById("pill-wave"), 14);
const appWindow = window.__TAURI__.window.getCurrentWindow();
let ui = null, os = "", hideTimer = null, pillTimer = null, mini = false;
// Where this window's top-left corner is on the screen, in points. The page's
// own screenX/screenY are not reliable inside a webview on macOS.
let origin = { x: 0, y: 0 };

const ARROW = '<svg viewBox="0 0 24 24"><path d="M4 2l16 9-7 2-3 8z" fill="currentColor" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>';

async function load() {
  const state = await invoke("get_state");
  ui = state.config.ui;
  os = state.os;
  applyAccent(ui);
  ptr.style.setProperty("--pc", ui.pointer_color);
  ptr.style.setProperty("--ps", ui.pointer_size + "px");
  ptr.innerHTML = ui.pointer_style === "arrow" ? ARROW : "";
  mini = state.config.bubble.mini;
  if (!quiet()) pill.hidden = true;
  const [position, factor] = await Promise.all([appWindow.outerPosition(), appWindow.scaleFactor()]);
  origin = { x: position.x / factor, y: position.y / factor };
}

// The pill speaks for Nanodive whenever the bar itself is not on screen:
// hidden completely, or folded down to the round button.
const quiet = () => !!ui && (ui.hide_bubble || mini);

// What you said stays up long enough to read before the status replaces it.
let heldUntil = 0, heldTimer = null;

function say(text, listening, ms, kind) {
  if (!quiet()) return;
  clearTimeout(heldTimer);
  const wait = heldUntil - Date.now();
  if (wait > 0 && kind !== "heard") { heldTimer = setTimeout(() => say(text, listening, ms, kind), wait); return; }
  clearTimeout(pillTimer);
  pill.hidden = false;
  pill.className = kind ? "answer " + kind : "";
  pill.classList.toggle("listening", !!listening);
  pillText.textContent = text;
  if (ms) pillTimer = setTimeout(() => (pill.hidden = true), ms);
}

listen("pointer", ({ payload: p }) => {
  if (!ui || ui.pointer_style === "none") return;
  // Windows reports positions in device pixels; the page works in CSS pixels.
  const scale = os === "windows" ? window.devicePixelRatio : 1;
  ptr.style.left = p.x / scale - origin.x + "px";
  ptr.style.top = p.y / scale - origin.y + "px";
  ptr.className = ui.pointer_style;
  void ptr.offsetWidth; // restart the animation
  ptr.classList.add("show");
  if (p.action !== "move" && p.action !== "scroll") ptr.classList.add("click");
  clearTimeout(hideTimer);
  hideTimer = setTimeout(() => ptr.classList.remove("show"), 1600);
});

// Waiting for its name, Nanodive stays out of sight: no "Listening" pill.
let armed = false;
listen("wake", ({ payload }) => { armed = !!payload.armed; if (armed && pill.classList.contains("listening")) pill.hidden = true; });
listen("pill", ({ payload }) => say(payload.text, false, payload.ms, "done"));

listen("mic-level", ({ payload: level }) => {
  if (armed) return;
  if (level < 0) { wave.reset(); say("Transcribing…", false, 8000); return; }
  say("Listening", true);
  wave.push(level);
});

listen("agent", ({ payload: ev }) => {
  if (ev.kind === "start") { heldUntil = 0; say(`“${ev.task}”`, false, 0, "heard"); heldUntil = Date.now() + 1800; }
  else if (ev.kind === "status") say(ev.state === "looking" ? "Looking…" : "Thinking…");
  else if (ev.kind === "step") say(ev.label);
  else if (ev.kind === "paused") say("Paused: you are using the mouse. Click the round button to continue.", false, 0, "ask");
  else if (ev.kind === "confirm") say(`${ev.thought || ev.label} — in ${ev.seconds} seconds`, false, ev.seconds * 1000, "ask");
  else if (ev.kind === "note") say(ev.message, false, 6000, "error");
  else if (ev.kind === "done") say(ev.message, false, Math.min(14000, 5000 + ev.message.length * 60), "done");
  else if (ev.kind === "error") say(ev.message, false, 10000, "error");
});

listen("bubble-mini", ({ payload }) => { mini = !!payload; if (!quiet()) pill.hidden = true; });
listen("config", load);
load();
