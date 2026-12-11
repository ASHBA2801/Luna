# Luna

Luna is a Windows-first Rust prototype for a protected reading browser and an on-device research agent. Its intended design separates trusted browser controls, an authorized request broker, an inert reading view, and isolated workers. Official provider workflows open separately in their supported clients.

**Status: early prototype, not a usable protected browser.** Public navigation and local research are not enabled. The native reader currently loads only a synthetic loopback HTTPS fixture. Privacy, isolation, memory and release claims remain subject to the gates in the implementation plan.

## What exists today

- A native Windows browser UI fixture with tabs, session history, find, query and redirect consent, bookmarks, and a reading-text preference. Launch it with `cargo run --locked --features fixture-ui --bin luna-ui` and choose **Open test pages** or enter `luna.test`. [Browser UI plan and test instructions](docs/browser-ui-implementation-plan.md)
- A native Win32 fixture reader and a local HTTPS fixture server. The reader displays bounded, reduced text and links after an explicit approval; the automated smoke mode approves the fixture for testing.
- A standalone launcher and a fixture Agents panel for fixed provider destinations. The panel previews choices by default. Add `-- --official-handoffs` to the fixture launch command to enable opening a chosen provider in the default browser. Account-specific workflows remain pending.
- Synthetic WebView2 profile and recovery probes and an AppContainer/Job Object worker probe. WebView2 is limited to experimentation; the native reader is the provisional fallback.
- Offline request approval and parser-boundary preparation, plus standalone memory admission and in-memory tab lifecycle models. These are not connected to a production broker, live tabs, or operating-system pressure events.

Read [the implementation plan](IMPLEMENTATION_PLAN.md) for phase tasks and exit gates, [the architecture](architecture.md) for the intended boundaries and privacy rules, and [the agent log](agent%20log.md) for actual changes and verification. [Phase 0 evidence](docs/phase-0/evidence.md) contains the detailed measurements and limitations. [agentLog.md](agentLog.md) preserves earlier checkpoints; the required ongoing log is `agent log.md`.

## Requirements

- Windows with a Rust toolchain supporting edition 2024, Cargo, rustfmt, and Clippy. A Windows C++ build toolchain may be needed for native dependencies.
- WebView2 Runtime for the WebView2 probe. The native fixture and offline unit tests do not establish WebView2 isolation.
- Dependencies available through Cargo, or already cached for offline builds. No production service credentials or model are required for the fixture and offline policy tests.

## Build and check

From the repository root in PowerShell:

```powershell
cargo build --locked --bins
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

Add `--offline` to the Cargo build, test, and Clippy commands if all dependencies are already cached. For the existing workspace cache, the following can be used in the current PowerShell session:

```powershell
$env:CARGO_HOME = Join-Path (Get-Location) 'target/cargo-home'
cargo test --offline --locked
```

## Run the prototypes

Build the binaries first. To start the synthetic fixture server and run the automated native reader smoke check:

```powershell
cargo build --locked --bins
.\docs\phase-0\verify-native.ps1
```

Use `-Manual` to open the reader and click the approval button yourself. The script starts and stops the local server, generates fixture evidence under ignored `evidence/`, and checks for exactly one approved fixture request. It does not substitute for independent packet or DNS capture.

Launch the independent provider handoff window with:

```powershell
cargo run --locked --bin luna-handoffs
```

The Windows-only synthetic probes can be started with `cargo run --locked --bin luna-webview-probe` and `cargo run --locked --bin luna-worker-probe`. Their results depend on Windows runtime and sandbox permissions; see the evidence document before interpreting them. The model benchmark script requires separately obtained benchmark inputs and is documented alongside the evidence.

## Privacy and memory design

The intended protected path permits only explicitly authorized exact HTTPS document requests, with fresh approval for changed redirect destinations. The broker must validate DNS and the connected peer, omit cookies and credentials, bound inputs, and reduce content to an inert reading representation. Protected documents, history, and resume records are intended to remain in bounded session memory; preferences and explicitly saved bookmarks are the planned durable exceptions. Provider sessions remain separate. These are design requirements, not verified guarantees of the current prototype.

The planned application-wide resident-memory ceiling is 4,000,000,000 bytes. Low Memory mode targets one live protected view and one restore at a time, with 512 MiB steady-state and 768 MiB controlled-workload targets. These targets have not been validated on a supported 4 GB machine. The offline admission model requires caller-supplied measurements and does not enforce real process limits.

## Roadmap and open gates

1. **Phase 0 — engine, privacy and memory:** native fixture and synthetic probes exist. Independent packet and DNS capture, production process isolation, and supported 4 GB measurements remain open.
2. **Phase 1 — shell and handoffs:** the standalone handoff prototype exists; protected navigation, tabs, state and representative provider workflows remain unfinished.
3. **Phase 2 — request policy and content:** offline approval and fixture parser boundaries exist; destination and peer validation, redirects, broker enforcement, consent UI and isolation fixtures remain unfinished.
4. **Phase 3 — memory, tabs and windows:** offline admission and tab lifecycle tests exist; real memory accounting, view unloading, restore, parking and observed reclamation remain unfinished.
5. **Phase 4 — local research:** integrate and confine an on-device worker, add a cited research loop, cancellation and scheduling.
6. **Phase 5 — Windows beta:** package and verify installation, memory, privacy, recovery and research quality.
7. **Phases 6–8 — optional integrations:** evaluate a local Codex panel, separately isolated provider tabs and provider adapters after their respective gates.

## Working on the project

Follow [AGENTS.md](AGENTS.md): read `agent log.md` before exploring the workspace, consult the relevant plan and architecture sections, and append a record for every coherent batch of changes. Update the architecture or plan when their stated boundaries or phase gates change. Keep protected content, credentials, and sensitive paths out of the log. Planned verification must remain distinct from checks that actually passed.
