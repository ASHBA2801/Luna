# Agent log

This is the append-only record of agent changes in this workspace. Each entry describes the files changed, verification results, and open work. Start with the latest entries before exploring files. [Agent instructions](AGENTS.md)

## 2026-12-10 · Reorganized the browser implementation documents

- **Task.** Split the implementation plan into phases, document the complete design, and establish agent change tracking.
- **Files changed.** Updated [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) with nine phases, numbered tasks, dependencies, and exit gates. Created [architecture.md](architecture.md) with system boundaries, process responsibilities, request and data isolation, state ownership, memory and window scheduling, and provider integration paths. Created [AGENTS.md](AGENTS.md) with the read-before-exploration and append-after-change rules. Created this log.
- **Verification.** This entry records documentation work. No application, provider, or physical-device tests ran.
- **Open work.** Phase 0 starts with the isolated protected reading fixture. Engine selection, RAM targets, and embedded provider compatibility need runtime evidence. This is the first recorded log entry. The earlier plan supplied the prior design context.
- **Documentation checks passed.** Verified nine ordered phases, 46 unique task IDs, nine exit gates, architecture coverage, agent logging rules, and local Markdown links.

## 2026-12-11 · Phase 0 baseline

- **Files changed.** Recreated `agent log.md` at the path required by `AGENTS.md`. That path had no earlier history. `agentLog.md` retains the earlier documentation entry and tracks Phase 0 checkpoints as requested.
- **Verification.** Read `AGENTS.md`, Phase 0 of `IMPLEMENTATION_PLAN.md`, the affected boundaries in `architecture.md`, and the existing `agentLog.md` entry. Found no application code or local commits. Confirmed the configured GitHub repository is empty.
- **Open work.** Implement and measure the Phase 0 spike.

## 2026-12-11 · Phase 0.1 native vertical slice

- **Files changed.** Added `.gitignore`, `Cargo.toml`, `Cargo.lock`, `fixtures/reading.html`, `src/lib.rs`, `src/main.rs`, `src/window.rs`, and `src/bin/luna-fixture.rs`. Added a fixed-destination Rust TLS broker, an ephemeral loopback HTTPS server, bounded inert document extraction, and a trusted native approval button and text reader. The WebView2 dependencies prepare a separate synthetic engine experiment. Added this checkpoint to both logs.
- **Verification.** `cargo test --offline --locked` passed the parser regression test. `cargo build --offline --locked --bins` passed. On Windows build 26300.10248, the visible Win32 reader smoke check confirmed the expected text and one link. The server recorded exactly one approved `GET /reading` and no unexpected headers. This check used synthetic loopback TLS with a fresh locally trusted certificate.
- **Open work.** Independent packet and DNS capture, restricted process coverage, WebView2 profile lifecycle, 4 GB memory measurement, and the engine decision remain open. The local Git push encountered incompatible repository hashes. The baseline was published through the GitHub connector.

## 2026-12-11 · Phase 0.2–0.4 WebView2 synthetic probe

- **Files changed.** Added `src/bin/luna-webview-probe.rs` and `src/spike/webview.rs`. Updated `src/window.rs` for multiple native windows and `Cargo.toml` for Windows process inventory and isolation APIs. Added this checkpoint to both logs. The WebView2 binary loads only the compiled synthetic fixture through an inert template, enables InPrivate, verifies its disposable profile, denies additional navigation and network resource requests, and reports scoped process and file counts.
- **Verification.** WebView2 158.0.4370.61 on Windows 26H2 build 26300.10248 loaded both synthetic views. The final rerun recorded 135 files totaling 6,212,992 bytes after WebView2 exited. Normal profile cleanup passed. A deliberate interrupted run left its profile, and the next startup removed it and completed a clean run. The sandboxed launch returned an empty runtime process inventory, so the verified rerun used the normal Windows runtime outside the tool sandbox.
- **Memory observations.** Total visible physical RAM was 16,873,545,728 bytes. One and two views used 323,260,416 and 381,325,312 bytes summed working set. A successful suspend did not reclaim memory in the measured interval. Closing the second view reduced working set to 327,409,664 bytes. The host alone used 20,803,584 bytes after both views closed. These are settled samples on this machine, not startup peaks or 4 GB evidence.
- **Open work.** `pktmon` and a DNS ETW session failed with Windows access denied. The probe's application controls do not establish a process-level network boundary. Representative inference, independent traces, and target-hardware acceptance remain pending.

## 2026-12-11 · Phase 0.2 and 0.4 restricted worker and Job Object

- **Files changed.** Added `src/bin/luna-worker-probe.rs` and `src/spike/worker.rs`. Added this checkpoint to both logs. The probe starts a synthetic worker suspended with an AppContainer SID and no capabilities, assigns a 64 MiB Job Object, and then lets the worker launch one child. The worker receives Windows profile variables needed for AppContainer startup and no application environment variables or inherited handles. Its copied binary and temporary profile are removed on normal exit.
- **Verification.** The trusted control connected to an ephemeral loopback listener. The AppContainer worker and child both verified their container token and job membership. The listener accepted no connection from the worker or child. Both committed 4 MiB and failed to commit 96 MiB under the job limit. Windows accounted for four total processes in the job. The build passed. An initial empty environment and an exact expected process count were corrected after Windows runs exposed these assumptions.
- **Open work.** The probe covers synthetic loopback TCP and commit enforcement. External egress, DNS, per-process trace coverage, actual inference isolation, and applying Job Object limits to the WebView2 process group remain unverified.

## 2026-12-11 · Phase 0.4 benchmark and 0.5 engine decision

- **Files changed.** Added `docs/phase-0/verify-native.ps1`, `docs/phase-0/measure-model.ps1`, and `docs/phase-0/evidence.md`. Updated `src/main.rs` to report native fixture working set and private commit during smoke runs. Simplified `src/spike/worker.rs` dispatch as requested by Clippy. Updated `architecture.md` with the provisional native boundary and `IMPLEMENTATION_PLAN.md` with the open gate and its dependency on target evidence. Added this checkpoint to both logs. Generated build outputs, downloaded public benchmark inputs, and raw synthetic measurements are ignored under `target/` and `evidence/`.
- **Verification.** Passed locked Rust build and tests, formatting, Clippy with warnings denied, local Markdown link checks, and the automated native one-request smoke. The native fixture peaked at 18,026,496 bytes of working set. SHA-256-verified llama.cpp b13146 and the official SmolLM2-360M-Instruct Q8_0 completed a startup-plus-one-token run and 512, 1,024, and 2,048 token runs. On this host the 2,048-token run peaked at 511,148,032 bytes of working set and 191,922,176 sampled private bytes. Model and browser were measured separately. The synthetic WebView2 recovery and isolated worker runs passed as recorded above.
- **Decision and open gate.** Use the native reader as a provisional fallback and restrict WebView2 to the synthetic probe. An independent packet and DNS trace remained unavailable after the normal-account rerun reported Windows access denied. No supported 4 GB laptop was available. Actual model confinement, process-level isolation and captures for the chosen protected route, combined RAM and paging measurements, and selection of a safe context on that device remain open. Phase 1 stays gated. Keep the beta estimate provisional.

## 2026-12-11 · Phase 1 official handoff preparation

- **Files changed.** Added `src/providers.rs` and `src/bin/luna-handoffs.rs` for a standalone native launcher with fixed official destinations and execution-location labels; local research is shown as unavailable. Updated `src/lib.rs`, `src/window.rs`, and `Cargo.toml` to expose the selection, route native button commands, and call Windows ShellExecute. Updated `architecture.md` and `IMPLEMENTATION_PLAN.md` to record this independent preparation while the Phase 0 gate remains open. Updated `agent log.md` and `agentLog.md` with this checkpoint. Build artifacts under ignored `target/` were regenerated.
- **Verification.** Using the existing `target/cargo-home` cache, `cargo test --offline --locked` passed two tests, `cargo build --offline --locked --bins` passed, `cargo fmt --check` passed, and `cargo clippy --offline --locked --all-targets -- -D warnings` passed. The first offline attempt with the default Cargo cache failed because dependencies were absent; an online attempt could not reach crates.io. Clippy initially identified a collapsible condition, which was corrected. The URL test verifies the fixed destinations contain no query, fragment, or credentials; code passes no launch parameters or working directory.
- **Open work.** The window and actual default-browser launches were not interactively tested, and account-specific Codex and plugin workflows remain unverified. The launcher is separate from the future browser shell. Protected navigation, renderer recovery, preferences, bookmarks, and the remaining Phase 1 workflows are not implemented. Phase 0 still requires independent network and DNS capture, production isolation verification, and supported 4 GB hardware measurements before protected browsing proceeds.

## 2026-12-11 · Phase 2.1 offline approval preparation

- **Files changed.** Added `src/request_policy.rs` and exposed it in `src/lib.rs`: HTTPS destination syntax validation, fragment removal, query-preserving scoped approvals, expiration, cancellation, and single-use checks. Updated `architecture.md` and `IMPLEMENTATION_PLAN.md` to identify this offline preparation and preserve the Phase 0 gate. This entry records its own append.
- **Verification.** `cargo fmt`, `cargo test --offline --locked` (five tests passed), and `cargo clippy --offline --locked --all-targets -- -D warnings` passed using the existing local Cargo cache.
- **Open work.** This component is not connected to a broker or UI; it does not validate DNS or peers, handle redirects, enforce GET at dispatch, or establish process isolation. Protected public browsing remains disabled. Independent capture and target-hardware checks remain open.

## 2026-12-11 · Phase 2.4 parser input boundary

- **Files changed.** Updated `src/lib.rs` to enforce the existing 64 KiB limit before parsing and added a synthetic hostile-markup regression. Updated `src/spike/webview.rs` to handle the bounded parser's error. This entry records its own append.
- **Verification.** The first test build failed because the WebView2 probe still called the old parser; its call was updated. `cargo fmt`, `cargo test --offline --locked` (six tests passed), and `cargo clippy --offline --locked --all-targets -- -D warnings` then passed with the local Cargo cache.
- **Open work.** This is a fixture parser boundary, not a verified public broker or complete sanitizer assessment. Decompression, redirect and peer validation, opaque links, UI and independent isolation fixtures remain unfinished. The Phase 0 and Phase 2 exit gates remain open.

## 2026-12-11 · Phase 3 offline admission foundation

- **Files changed.** Added `src/memory.rs` and exposed it from `src/lib.rs`. The standalone policy checks synthetic whole-app samples, explicit outstanding reservations, Low Memory view and restore concurrency, pressure, and sustained recovery. Updated `architecture.md` and `IMPLEMENTATION_PLAN.md` to identify the preparation and its limitations. This entry records its own append.
- **Verification.** With the existing local Cargo cache, `cargo fmt`, `cargo test --offline --locked` (nine tests passed), and `cargo clippy --offline --locked --all-targets -- -D warnings` passed.
- **Open work.** The policy has no process inventory, allocation integration, Windows pressure listener, or real release enforcement. Its threshold is provisional and no 4 GB hardware target has been verified. Earlier browsing and isolation gates remain open.

## 2026-12-11 · Phase 3 offline tab lifecycle foundation

- **Files changed.** Added `src/tabs.rs` and exported it in `src/lib.rs`. This in-memory, single-window model bounds tab records and history, identifies eligible least-recently-focused tabs, retains records after failed restores, and rejects restore results after selection changes, navigation, or closure. Updated `architecture.md` and `IMPLEMENTATION_PLAN.md` to describe the prototype and its integration boundaries. This entry records its own append.
- **Verification.** `cargo fmt`, `cargo test --offline --locked` (12 tests passed, including a synthetic 50-tab lifecycle and stale completions), and `cargo clippy --offline --locked --all-targets -- -D warnings` passed. The first Clippy run failed on a collapsible conditional and passed after correction.
- **Open work.** No real tab, document, view, link registry, consent flow, position restoration, process memory measurement, window parking, or disk inspection is connected or verified. The model does not establish that unloading reclaims RAM. Earlier privacy and target-device gates remain open.

## 2026-12-11 · Project README

- **Files changed.** Added `README.md` with the project status, requirements, build and prototype instructions, intended privacy and memory design, phase roadmap, open gates, and links to authoritative documentation. This entry records its own append.
- **Verification.** Reviewed commands against `Cargo.toml`, the native fixture executable and verification script, and project documentation. README links were checked locally. No code changed; runtime checks were not rerun.
- **Open work.** The existing Phase 0–3 gates and integration work remain open as described in the plan and preceding entries.

## 2026-12-11 · Phase 1 browser UI implementation plan

- **Files changed.** Added `docs/browser-ui-implementation-plan.md` with the Windows layout, browser references, keyboard and consent behavior, milestone dependencies, and manual acceptance checklist. Updated `IMPLEMENTATION_PLAN.md` to link to it and allow UI development against bundled fixtures while the Phase 0 gate is open. This entry records its own append.
- **Verification.** Checked the official Chrome, Brave, Firefox, and Edge references, resolved local plan links, and checked Markdown tables, fences, and whitespace. `git diff --check` passed. This batch changed documentation only. Runtime checks were not rerun.
- **Open work.** Implement the native fixture shell and run its keyboard, mouse, scaling, accessibility, and recovery scenarios. Live protected navigation awaits Phase 0 evidence and the applicable Phase 2 broker checks.

## 2026-12-11 · Browser UI A · Windows fixture shell

- **Files changed.** Added the opt-in `fixture-ui` Cargo feature and `src/bin/luna-ui.rs`, `src/fixture_browser.rs`, `src/fixture_ui.rs`, `fixtures/ui-article.html`, and `fixtures/ui-notes.html`. Updated `src/lib.rs` and `src/window.rs` to expose the fixture shell and support filtered native input. Added the existing `README.md` and `docs/browser-ui-implementation-plan.md` drafts to version control. Updated `IMPLEMENTATION_PLAN.md` and `architecture.md` with the offline shell boundary. This entry records its own append.
- **Verification.** The first build exposed Win32 API binding differences, which were fixed. `cargo fmt`, `cargo test --offline --locked --features fixture-ui` (14 tests), and `git diff --check` passed. Manual Windows input and build evidence are tracked in the next stage.
- **Open work.** Add scripted consent and navigation recovery, local controls and handoffs, and capture Windows acceptance evidence. The production connection remains gated.

## 2026-12-11 · Browser UI B · Repeatable fixture QA

- **Files changed.** Updated `src/fixture_browser.rs` and `src/fixture_ui.rs` with query and changed-destination confirmations, scripted blocking, failures, unsupported content, Stop and late-result checks, simulated unloading and restore, protection counts, and test commands. Added `docs/browser-ui/verify-fixture.ps1` and updated `docs/browser-ui-implementation-plan.md` with launch instructions and evidence. Generated cropped screenshots and loopback verification files under ignored `evidence/`. This entry records its own append.
- **Verification.** Locked offline build, 16 tests, formatting, and Clippy passed during the stage. The first Windows harness run reached Find and history, then missed a menu action because its pointer coordinates were not DPI-aware. The corrected run passed the keyboard and pointer sequence at DPI 120 on Windows 26H2 build 26300.10248. It observed zero canceled target dispatches, one approved query dispatch, one approved redirect-target dispatch, and two dropped late results. The existing HTTPS smoke recorded exactly one approved GET and no unexpected headers.
- **Open work.** Narrator, high contrast, first-use participant, remaining DPI runs, and the Phase 0 and Phase 2 production evidence remain open.

## 2026-12-11 · Browser UI D · Local controls and provider handoffs

- **Files changed.** Added `src/fixture_profile.rs` for bounded local preferences and explicit bookmarks with atomic replacement. Updated `src/fixture_ui.rs` and `src/fixture_browser.rs` with the bookmark and settings actions, responsive Agents panel, native accessibility labels, and stable tab-scoped command handling. Updated `src/window.rs` and `src/bin/luna-handoffs.rs` to share the fixed Windows launcher. Updated `src/lib.rs`, `Cargo.toml`, and new `build.rs` for the profile module, accessibility bindings, and native Windows visual styles. Updated `README.md`, `IMPLEMENTATION_PLAN.md`, `architecture.md`, `docs/browser-ui-implementation-plan.md`, and `docs/browser-ui/verify-fixture.ps1`. Generated local test profiles, screenshots, and build outputs under ignored `evidence/` and `target/`. This entry records its own append.
- **Verification.** The locked offline build, default suite (12 tests), fixture suite (16 tests), Clippy with warnings denied, formatting, and whitespace checks passed. The final desktop run at DPI 120 passed narrow consent, keyboard and pointer navigation, panel focus, disabled Local research, preview handoff, and profile restart. The saved bookmark re-entered query consent, while the previous session cleared. Windows Active Accessibility returned the address and reader names. The PowerShell UI Automation client did not return the custom edit names. The separate real handoff check confirmed Windows accepted the fixed ChatGPT URL after the harness waited for window layout.
- **Open work.** Milestone C remains gated by Phase 0 isolation and 4 GB hardware evidence and the applicable Phase 2 production broker verification. Narrator, high contrast, additional DPI runs, unprompted first use, and account workflows remain pending.

## 2026-12-11 · Consolidate agent history

- **Files changed.** Merged all distinct entries into `agentLog.md`, removed `agent log.md`, and updated `AGENTS.md` and `README.md` to point to the canonical log. This entry records its own append.
- **Verification.** Compared entries after normalizing line endings and retained the original Phase 0–1 history and subsequent entries.
- **Open work.** Phase 2 implementation and release evidence are tracked below.

## 2026-12-11 · Phase 2 broker transport

- **Files changed.** Added `src/broker.rs`, extended `src/request_policy.rs` with a non-consuming check, reused the pinned HTTPS transport for the fixed loopback fixture through `src/lib.rs`, and updated `architecture.md`. This entry records its own append.
- **Verification.** Passed the 19-test fixture-enabled library suite, locked offline binary build, and Clippy with warnings denied after correcting one IPv4 match style lint. The native loopback TLS smoke observed exactly one GET and zero unexpected headers. The synthetic checks covered mixed public and private DNS answers, changed redirects, and cancellation before transport.
- **Open work.** The broker has no public shell entry point. Release trust configuration, redirect and body coverage over real TLS fixtures, independent HTTP and DNS traces, and protected renderer and model process isolation remain open.

## 2026-12-11 · Phase 2 reading controls and isolation fixtures

- **Files changed.** Added `src/document_links.rs` for opaque, scope-bound link selection. Updated `src/fixture_browser.rs`, `src/fixture_ui.rs`, `src/lib.rs`, and `src/request_policy.rs` with link invalidation, bounded link destinations, active-markup filtering and the Protection panel explanation. Added Windows TLS coverage in `src/broker.rs` for redirect handling, cookie and validator isolation, and response limits. Updated `architecture.md`, `IMPLEMENTATION_PLAN.md`, and `README.md`, and added `docs/phase-2/evidence.md`. Git publishing scratch files and fixture output are under ignored `evidence/`. This entry records its own append.
- **Verification.** Passed the locked all-feature test suite (21 tests), binary build, formatting, Clippy, the one-request native reader smoke, and the synthetic AppContainer worker probe. Synthetic TLS fixtures observed six expected requests and no Cookie, validator, or other unexpected headers. The desktop harness timed out twice waiting for the foreground window. Packet Monitor and DNS ETW returned access denied. The available host has about 16 GB RAM.
- **Open work.** Public navigation is gated. Release TLS trust, production shell and cancellation integration, the actual inference process tree, and independent packet, DNS, and 4 GB evidence remain open.
