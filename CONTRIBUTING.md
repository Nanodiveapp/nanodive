# Contributing to Nanodive

Thanks for helping. Nanodive stays small on purpose, so the best changes are focused ones.

## Set up

```bash
npm install
npm run dev
cd src-tauri && cargo test
```

You need Rust, Node 18+, and CMake (or pass `--no-default-features` to skip local Whisper).

## Where things are

- `src-tauri/src/agent.rs`: the look, think, act loop.
- `src-tauri/src/providers.rs`: the provider list. Adding an OpenAI-compatible provider is one line.
- `src-tauri/src/input.rs`, `screen.rs`: mouse, keyboard and screenshots.
- `ui/`: the bar and Settings. Plain HTML, CSS and JS, no build step.

## Pull requests

- One change per pull request, with a short note on how you tested it and on which OS.
- Keep dependencies few. Say why a new one is needed.
- Run `cargo test` and `cargo clippy` before sending.
- Nothing may send data anywhere the user did not choose. No telemetry.

## Most wanted

- Testing and fixes on Windows and Linux.
- New providers and better prompts for small local models.
- Translations of the interface.

## How we work together

Please follow the [code of conduct](CODE_OF_CONDUCT.md). How decisions are made is described in [GOVERNANCE.md](GOVERNANCE.md).
