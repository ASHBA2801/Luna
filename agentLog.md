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
