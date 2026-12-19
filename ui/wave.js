// A small live waveform: a row of bars fed with loudness values from 0 to 1.
function Wave(node, count = 24) {
  node.classList.add("wave");
  node.replaceChildren();
  const bars = Array.from({ length: count }, () => node.appendChild(document.createElement("i")));
  const levels = new Array(count).fill(0);
  const draw = () => bars.forEach((bar, i) => (bar.style.height = 10 + levels[i] * 90 + "%"));
  return {
    push(level) {
      // Speech is quiet on a 0 to 1 scale; the square root makes it visible.
      levels.push(Math.min(1, Math.sqrt(Math.max(0, level)) * 1.7));
      levels.shift();
      draw();
    },
    reset() {
      levels.fill(0);
      draw();
    },
  };
}

// Lighter and darker versions of a #rrggbb colour, for gradients.
function shade(hex, amount) {
  const n = parseInt(hex.slice(1), 16);
  const mix = (c) => Math.round(amount >= 0 ? c + (255 - c) * amount : c * (1 + amount));
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map(mix);
  return "#" + [r, g, b].map((c) => c.toString(16).padStart(2, "0")).join("");
}

function applyAccent(ui) {
  const root = document.documentElement.style;
  root.setProperty("--accent", ui.accent);
  root.setProperty("--accent-lite", shade(ui.accent, 0.45));
  root.setProperty("--accent-2", shade(ui.accent, -0.35));
  root.setProperty("--orb", ui.orb_size + "px");
}
