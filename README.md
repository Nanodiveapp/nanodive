<div align="center">

<img src="ui/icons/app.svg" width="88" alt="Nanodive logo">

# Nanodive

**The tiny open-source alternative to OpenAI Skydive.**

Tell your computer what to do, by voice or by typing, and watch it do it.<br>
A 7 MB desktop AI agent (computer-use agent) that works with any model: Ollama and other local LLMs, OpenAI, Claude, Gemini and more.<br>
A lighter take on the idea behind Skydive and Freefall.

[![License: MIT](https://img.shields.io/badge/license-MIT-38bdf8.svg)](LICENSE)
[![Built with Tauri](https://img.shields.io/badge/built%20with-Tauri%202%20%2B%20Rust-2563eb.svg)](https://tauri.app)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-8b98ad.svg)](#platforms)
[![Stars](https://img.shields.io/github/stars/Nanodiveapp/nanodive?style=flat&color=fbbf24)](https://github.com/Nanodiveapp/nanodive/stargazers)

[**Download**](https://github.com/Nanodiveapp/nanodive/releases/latest) · [Website](https://nanodive.app) · [Sponsor](#sponsors) · [How it works](#how-it-works) · [Build from source](#build-from-source)

<sub>Your logo could be here: <a href="mailto:hello@nanodive.app?subject=Top%20sponsor%20spot%20on%20Nanodive">become the top sponsor</a>.</sub>

<img src="docs/drawing.gif" width="820" alt="Nanodive draws and colours a fish, a cat and a dog in a Paint web page, moving the mouse by itself">

*"Draw a fish, a cat and a dog side by side, and colour them in."*<br>
One sentence, 57 steps, 87 seconds (shown at 6x speed). Watch it flood the page yellow by mistake, notice, and undo it.

</div>

## Everyday things, too

<img src="docs/demo.gif" width="820" alt="Nanodive as a small round button: a blue pointer flies to each Calculator button, presses it, and a small pill shows the answer">

A sum on the Calculator, a search, a form to fill in: folded down to one round button, it presses the real buttons while you watch.

## Watch the tour

<a href="docs/tour.mp4"><img src="docs/tour-poster.png" width="820" alt="Play the two-minute tour of Nanodive: what it does, how to set it up, and how to make it yours"></a>

Two minutes, with sound: what it does, how to set it up, and how to make it yours. Click the picture to play.

## Why Nanodive

Skydive showed what a computer-use agent on your desktop can do. Nanodive is the same idea, small enough to read and open enough to own:

- **Tiny.** A 7 MB app and a 3 MB installer on macOS. No Electron, no bundled browser.
- **Any model.** You are not tied to one company. Use a model on your own machine, or any cloud provider.
- **Private if you want it.** With a local model and local Whisper, nothing leaves your computer.
- **Readable.** The agent loop is one Rust file you can read in a sitting. No framework.

## Features

| | |
|---|---|
| **A small, quiet bar** | Press a shortcut anywhere and type or speak a task. One line shows what Nanodive is doing, then the answer; the full list of steps opens only if you ask. Drag it, resize it, or fold it down to one round button. |
| **Spoken replies** | Optional. The answer is read aloud with your computer's own voice: no key, no network. |
| **20+ model providers** | Ollama, LM Studio, OpenAI, Anthropic, Google Gemini, OpenRouter, Groq, DeepSeek, Mistral, xAI, Together, Fireworks, Cerebras, Z.ai, Moonshot, Qwen, Hugging Face, LiteLLM, or any OpenAI-compatible endpoint. Model lists are read live from the provider. |
| **Use the plan you already pay for** | With Codex CLI or Claude Code installed and signed in, Nanodive runs on your ChatGPT or Claude plan. No API key. |
| **Just talk** | Nanodive hears when you stop talking and acts; no button to press. With hands-free on, the microphone opens again by itself, so you can keep giving the next instruction, even while it is still working. Say "stop" to stop. |
| **Your wake phrase, any language** | Optional: no click at all. Choose your own phrase ("Hey Nanodive", "Salut Nano", "يا نانو") and Nanodive, listening on your own computer, acts when it hears it. For a short while after, follow-ups need no phrase: your model decides whether what it heard was meant for it, so talk in the room is ignored. No word lists, so it works in any language. |
| **Microphone your way** | Click to talk, keep listening, or wake phrase. Set how long a pause ends a request. |
| **Memory you can read** | Plain Markdown notes it reads before every request: who you are (`user.md`), how it should behave (`instructions.md`), what it has learned (`memory.md`) and what you asked (`history.md`). Edit them in Settings or any editor. Tell it something lasting and it writes it down. |
| **It keeps the thread** | Requests are a conversation, not one-offs. It knows which page is in front, so "search for best SEO tools" on Bing searches Bing, and "click login" means the login on this page. It remembers the last fifteen minutes of what you asked. |
| **Local voice** | Download a Whisper model, or Parakeet v3 (much quicker on older computers, 25 European languages), in Settings and speech is transcribed on your computer. With a quick model your words appear as you say them. |
| **Looks things up** | Optional, with an [Exa](https://exa.ai) key: questions about facts, news or how to do something are answered from one web search instead of clicking through a browser. |
| **Thinking: off, light or deep** | Choose how long the model thinks before each step. Off is the fastest, with models that can switch it off. |
| **Repeats what worked** (macOS) | Ask for the same thing in the same place and Nanodive does the steps that worked last time, without calling a model. Steps that click by position, send, delete or pay are never kept. |
| **Instant commands** | "go to google", "search for red shoes", "scroll down", "new tab", "press cmd+k", "open Safari" run in under a second, without calling a model. |
| **A pointer you can see** | A coloured pointer flies to the spot where Nanodive is about to click, drag or scroll. Choose its style, colour and size. |
| **Your shortcuts** | Show, talk and stop each have a global shortcut you can change. Hide the bar completely and work with shortcuts only. |
| **Background mode** (macOS) | Nanodive reads the front app's buttons and fields and presses them directly. Your own pointer does not move, nothing is aimed by pixel, and it falls back to the pointer for apps that do not describe their controls. |
| **Several actions per reply** | When the next few actions do not need a fresh look, the model sends them together, so a six-step job costs one model call instead of six. They start while the model is still writing the rest. |
| **Asks before risky actions** | A 5-second countdown with Cancel and Now before anything that sends, deletes, pays or enters a password. Checked in code, not left to the model. |
| **You stay in charge** | Move the mouse while Nanodive is about to act and it pauses until you say continue. A global shortcut, or Escape pressed twice, stops everything. It also stops by itself when it is going in circles. |
| **Dry run** | See the next action without anything being clicked. |
| **Mobile control** `PRO` | Watch your computer from your phone and send it tasks by typing or talking, through [nanodive.app](https://nanodive.app). |

### You watch the pointer, not a log

<img src="docs/pointer.png" width="820" alt="A blue pointer pressing a Calculator button while Nanodive sits as a small round button with a status pill">

### It stays out of your way

Fold the bar down to one round button. A small pill shows what Nanodive is doing, then the answer, and nothing else covers your screen.

<img src="docs/orb.png" width="820" alt="Nanodive folded to a round button, with a small pill at the bottom of the screen showing the answer">

### It asks before it does something you cannot undo

<img src="docs/confirm.png" width="820" alt="The Nanodive bar counting down before a delete action, with Cancel and Now buttons">

### Set up in a minute

<div align="center">
<img src="docs/settings.png" width="49%" alt="Settings: choosing a model provider">
<img src="docs/voice.png" width="49%" alt="Settings: local Whisper models for voice">
<img src="docs/appearance.png" width="49%" alt="Settings: appearance, quiet bar and spoken replies">
<img src="docs/general.png" width="49%" alt="Settings: safety options, dry run and step limit">
</div>

## Install

From a terminal, on macOS or Linux (no sudo):

```bash
curl -fsSL https://nanodive.app/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://nanodive.app/install.ps1 | iex
```

Or download the latest build from [Releases](https://github.com/Nanodiveapp/nanodive/releases/latest). Then open it and follow the short setup: pick a model, set up voice, grant permissions.

To update later, use Settings, General, Check for updates, or run `nanodive --update` in a terminal.

On macOS, grant **Screen Recording** and **Accessibility** when asked (Settings, Permissions shows what is missing), then reopen the app.

### Platforms

| Platform | State |
|---|---|
| macOS 10.15+ | Works. This is where Nanodive is developed. |
| Windows | Compiles from the same code. Not tested yet. |
| Linux | Compiles from the same code. Not tested yet. |

Reports and fixes for Windows and Linux are very welcome.

## Build from source

You need [Rust](https://rustup.rs), Node 18+, and CMake (for local Whisper).

```bash
git clone https://github.com/Nanodiveapp/nanodive.git
cd nanodive
npm install
npm run dev        # run the app
npm run build      # make an installer for this platform
```

No CMake? Build without local Whisper: `npm run tauri -- build -- --no-default-features`.

When you run from a terminal with `npm run dev`, macOS attaches the Screen Recording and Accessibility permissions to the terminal app.

## How it works

1. **Look.** Nanodive takes a screenshot of the main display and scales it down. On macOS it also reads the front app's controls.
2. **Think.** It sends the task, the actions so far, and the screenshot to the model you chose.
3. **Act.** The model replies with one action, or a short list, as JSON: press a listed control, click, drag, hover, type, key, scroll, open, done.
4. **Repeat** until the model says it is done, you press stop, or the step limit is reached.

The model is told never to enter passwords or payment details, and to ask before buying, sending or deleting. On top of that, Nanodive itself checks each action and counts down before a risky one so you can cancel. Neither is a guarantee: watch what it does, and use Dry run when trying a new model.

Default shortcuts: <kbd>⌥</kbd><kbd>Space</kbd> show or hide, <kbd>⌥</kbd><kbd>⇧</kbd><kbd>Space</kbd> talk, <kbd>⌥</kbd><kbd>Esc</kbd> stop on macOS; <kbd>Ctrl</kbd><kbd>Alt</kbd><kbd>Space</kbd>, <kbd>Ctrl</kbd><kbd>Alt</kbd><kbd>V</kbd>, <kbd>Ctrl</kbd><kbd>Alt</kbd><kbd>Esc</kbd> on Windows and Linux.

## Speed

Simple requests never reach a model. Everything else costs one model reply where it can: listed controls are pressed directly, several actions travel in one reply, and a one-step request is done and reported in the same reply.

A real run, spoken-style, one request after another (Intel MacBook Pro, Firefox, `google/gemini-3.8-flash` through OpenRouter, a local test site for the form):

| Said | What happened | Time |
|---|---|---|
| "go to google" | Opened Google. No model. | 0.9 s |
| "now search for nanodive open source desktop agent" | Opened the results. No model. | 0.9 s |
| "now click on the third result" | Pressed the third link. | 6.4 s |
| "ok go to localhost:8899" | Opened the test site. No model. | 0.9 s |
| "open register" | Pressed the Register link. | 3.3 s |
| "fill out the form: my name is Sam Lee, my email is … and the password is …" | Filled three fields in one reply. | 10.1 s, 5 of them the password countdown |
| "now create the account" | Pressed Create account. | 9.2 s, 5 of them the send countdown |

Each model step took one reply of 2 to 5 seconds. The two countdowns are the safety pause before entering a password and before submitting; turn them off in Settings, General if you prefer speed. Your numbers depend on your model: the step list in the bar shows the thinking time of every reply.

## What leaves your computer

| Setup | Sent | To |
|---|---|---|
| Local model (Ollama, LM Studio) + local Whisper | Nothing | |
| Cloud model | Your task, screenshots, the title and address of the page in front, your memory notes if memory is on, and, in Background mode, the names of the controls in the front app or web page (never your other tabs) | The provider you chose |
| Codex CLI or Claude Code | Your task and screenshots | OpenAI or Anthropic, through that program |
| Provider transcription | Your recording | The provider you chose |
| Look-ups, with an Exa key | Only the search words | Exa |
| Update check (can be turned off) | Only a request for the latest version number | GitHub, at start and every six hours |
| Mobile control on | Screen frames and step text | Nanodive Cloud, then the browser you signed in from. Not stored. |

With a wake phrase or keep-listening, sound is turned into text on your computer; only text that was addressed to Nanodive, or said right after a request, is sent to your model. Instant commands such as "go to…" and "search for…" are recognised in English; in other languages the same request goes through your model.

API keys are stored in the app's config file on your computer, readable only by your user account. There is no telemetry.

## Mobile control `PRO`

<img src="docs/mobile.png" width="260" align="right" alt="The Nanodive dashboard on a phone: live view of the computer, the steps it took, and a box to type or speak a task">

Mobile control is off until you connect under Settings, Mobile control. Click Connect: your browser opens with a short code, you confirm it while signed in, and the computer joins your account with no password typed into the app. Then open the site on your phone, sign in, and pick your computer. Only your own account can reach it, the bar shows a REMOTE badge while it is on, and nothing listens on your network.

The app needs no account, ever. First-run setup mentions mobile control once, with a way to skip it, and the bar suggests it one time after a few requests. That is all the selling the app does.

The app is free and open source, with every feature included. Mobile control runs through our servers, so it has a free daily allowance and a paid plan. That plan is what funds development.

## FAQ

**Is this made by OpenAI?** No. Nanodive is an independent project and is not affiliated with OpenAI.

**Which model should I use?** Any model that can read images. Larger vision models click more accurately; small local models are private and free but make more mistakes.

**Does it work offline?** Yes, with Ollama or LM Studio and a downloaded Whisper model.

**Is it safe?** A model controlling your computer carries risk. Nanodive shows a pointer before each action, has a stop shortcut and a step limit, but a model can still make mistakes. Watch it.

## Project layout

```
ui/          the bar and the settings window (plain HTML, CSS and JS, no build step)
src-tauri/   the app: agent loop, providers, screen, input, voice, mobile control
docs/        screenshots
```

## Sponsors

Nanodive is free and stays free. Sponsors pay for the time it takes to build it.

<table>
  <tr>
    <td align="center" width="50%">
      <a href="https://vibecode.surf"><img src="docs/sponsors/vibecode.svg" width="140" alt="VibeCode.surf logo"><br><b>VibeCode.surf</b></a><br>
      The AI code editor with a crew of agents that plan, write, run and test your code on your own computer.
    </td>
    <td align="center" width="50%">
      <a href="https://vibevideo.surf"><img src="docs/sponsors/vibevideo.svg" width="140" alt="VibeVideo.surf logo"><br><b>VibeVideo.surf</b></a><br>
      Create, edit and record videos with a text prompt: recorded, cut, captioned and voiced.
    </td>
  </tr>
</table>

VibeCode.surf and VibeVideo.surf are made by the author of Nanodive.

### Your logo here

**Want your logo and link here, on [nanodive.app](https://nanodive.app), or at the very top of this page?**<br>
Email **[hello@nanodive.app](mailto:hello@nanodive.app?subject=Sponsoring%20Nanodive)** and say which spot you'd like.

Our [Open Collective](https://opencollective.com/nanodive) page is still being approved. Once it is open, every payment and every expense will be public there.

## Contributing

Issues and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md). Good first areas: testing on Windows and Linux, new providers, and translations.

If Nanodive is useful to you, a star helps other people find it.

Questions about accounts or mobile control: hello@nanodive.app.

## Nanodive compared

How Nanodive differs from OpenAI Skydive and from [Freefall](https://github.com/walidboulanouar/freefall), the largest open-source alternative. The Skydive and Freefall columns come from their public pages in December 2026; check them for the current state.

| | Nanodive | OpenAI Skydive | Freefall |
|---|---|---|---|
| Open source | Yes, MIT | No | Yes, MIT |
| Models | Any: local or cloud, or your ChatGPT or Claude plan | OpenAI only | Any: local or cloud |
| Built with | Rust and Tauri, one 7 MB app | Part of the ChatGPT app | Swift app with a Python brain |
| Intel Macs | Yes | | No, Apple silicon only |
| Windows and Linux | Compile, untested | No | Preview |
| Control from your phone | Yes, through nanodive.app | | No |
| Works without taking your mouse | Yes on macOS, for apps that describe their controls | | Yes, Background mode |
| Price | Free. Mobile control has a paid plan | Needs a paid ChatGPT plan | Free |

Freefall does more today: live voice, a guide mode and an MCP server. Nanodive's aim is the small, readable version that runs anywhere.

Other open-source projects in this space: [opensky](https://github.com/search?q=opensky&type=repositories), [open-skydive](https://github.com/search?q=open-skydive&type=repositories), [DeskDive](https://github.com/search?q=DeskDive&type=repositories).

## License

[MIT](LICENSE). Provider logos are trademarks of their owners and are used only to identify each provider.
