# Luna

Luna is a Windows-first Rust prototype for a protected reading browser and an on-device research agent. Its intended design separates trusted browser controls, an authorized request broker, an inert reading view, and isolated workers. Official provider workflows open separately in their supported clients.

**Interactive Browser preview available on Windows.** Open ordinary websites in WebView2 with JavaScript, tabs, Back, Forward, and Reload. The protected reader and local research are still development prototypes.

Run from the repository root with the Microsoft Edge WebView2 Runtime installed:

```powershell
cargo run --locked --bin luna-browser -- https://www.google.com/
```

If you already built the project, run `./target/debug/luna-browser.exe` directly. Enter a website address in the toolbar. **Ctrl+L** selects the address, **Ctrl+T** opens a tab, and **Ctrl+W** closes a tab. The profile switcher opens separate persistent profile windows and disposable InPrivate windows. Website scripts and ordinary site storage are available. Page permissions, downloads, and external-app URL schemes are blocked in this preview.

Open **Settings** from the menu, enter **luna://settings** (also **chrome://settings**), or press **Ctrl+,**. Preferences and optional clean-exit tab restore are scoped to the persistent profile. Click the **Shield** icon on the right side of the Omnibox to open the 310px **Luna Shields** card. View blocked ads and trackers, toggle Shields UP/DOWN per site, or configure ad-block aggressiveness, cookie policy, consent-notice suppression, HTTPS upgrades, and Global Shields Defaults. The per-profile settings are stored in `<profile_dir>/shields_config.json`. Cross-site cookie blocking preserves first-party sign-ins. The strict WebView2 setting can suppress document cookie access while previously stored first-party cookies may still reach the network.

Use **Agent ▾** or **Ctrl+Shift+A** to open the docked side panel. Drag its left edge to resize it, or focus the divider and use the arrow keys. Each tab keeps its own conversation for the life of that tab. Use **Chat only** for questions and **Auto: Chat & Act** to request browser actions, then watch the steps or use **Pause** and **Stop**. When verification appears, complete it in the page and click **Resume**. The panel discovers live models from **Codex**, **Antigravity**, and optionally **Gemini API**. Gemini API keys are stored per persistent profile in Windows Credential Manager.

**Settings → Privacy & Security → Offer to save website passwords** enables WebView2 save prompts and autofill for the current profile. Saved passwords can be removed through **Clear browsing data**. InPrivate windows keep password saving off.

Agent Chat & Act uses trusted WebView2 input with a visible pointer. Fast Mode is the default and Deep Reasoning is available from the panel header. The panel warms the selected local provider, and Luna executes up to 12 same-screen actions per batch. Expand any step card to see Observe, LLM, and Execute times. Detected verification and repeated input failures pause for manual handling. You can enable numbered viewport images in Agent & Automation settings when the selected Codex model advertises image support. This shares visible page content with Codex.

### Windows installer and updates

Build the per-user Windows installer from the repository root.

```powershell
.\scripts\build_windows.ps1
```

The script produces `dist/LunaBrowserSetup-<version>.exe`, `dist/LunaBrowserSetup.exe`, and `dist/latest.json`. The installer supports a custom directory, registers Windows app and browser capabilities, and uses Microsoft's Evergreen bootstrapper if WebView2 is missing. The app checks for updates at startup and under **Settings → About Luna**. Updates verify the setup file against the manifest's SHA-256 before launch and preserve browser profiles. Publish the versioned setup executable and manifest at the URLs configured by the packaging script. Local packages are unsigned.

## What exists today

- A native Windows browser UI fixture with tabs, session history, find, query and redirect consent, bookmarks, and a reading-text preference. Launch it with `cargo run --locked --features fixture-ui --bin luna-ui` and choose **Open test pages** or enter `luna.test`. [Browser UI plan and test instructions](docs/browser-ui-implementation-plan.md)
- A native Win32 fixture reader and a local HTTPS fixture server. The reader displays bounded, reduced text and links after an explicit approval; the automated smoke mode approves the fixture for testing.
- A standalone launcher and a fixture Agents panel for fixed provider destinations. The panel previews choices by default. Add `-- --official-handoffs` to the fixture launch command to enable opening a chosen provider in the default browser. Account-specific workflows remain pending.
- Synthetic WebView2 profile and recovery probes and an AppContainer/Job Object worker probe. The native reader is the provisional fallback for protected reading.
- Offline request approval and parser-boundary preparation, plus standalone memory admission and in-memory tab lifecycle models. These are not connected to a production broker, live tabs, or operating-system pressure events.

Read [the implementation plan](IMPLEMENTATION_PLAN.md) for phase tasks and exit gates, [the architecture](architecture.md) for the intended boundaries and privacy rules, and [the agent log](agentLog.md) for actual changes and verification. [Phase 0 evidence](docs/phase-0/evidence.md) contains the detailed measurements and limitations.

## Requirements

- Windows with a Rust toolchain supporting edition 2024, Cargo, rustfmt, and Clippy. A Windows C++ build toolchain may be needed for native dependencies.
- Microsoft Edge WebView2 Runtime for the Interactive Browser and the WebView2 probe.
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
3. **Phase 2 — request policy and content:** the consent-gated HTTPS broker, bounded reader, and native fixture protections have synthetic coverage. Protected public navigation and the independent isolation gate remain open. See [Phase 2 evidence](docs/phase-2/evidence.md).
4. **Phase 3 — memory, tabs and windows:** offline admission and tab lifecycle tests exist; real memory accounting, view unloading, restore, parking and observed reclamation remain unfinished.
5. **Phase 4 — local research:** integrate and confine an on-device worker, add a cited research loop, cancellation and scheduling.
6. **Phase 5 — Windows beta:** package and verify installation, memory, privacy, recovery and research quality.
7. **Phases 6–8 — optional integrations:** evaluate a local Codex panel, separately isolated provider tabs and provider adapters after their respective gates.

## Working on the project

Follow [AGENTS.md](AGENTS.md): read `agentLog.md` before exploring the workspace, consult the relevant plan and architecture sections, and append a record for every coherent batch of changes. Update the architecture or plan when their stated boundaries or phase gates change. Keep protected content, credentials, and sensitive paths out of the log. Planned verification must remain distinct from checks that actually passed.
