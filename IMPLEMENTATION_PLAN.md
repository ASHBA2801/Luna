# Rust Agentic Browser Implementation Plan

Build a Windows-first protected browser with a Rust host, an isolated reading view, and an on-device research agent. Ship official ChatGPT, Codex, plugin, and Google Antigravity handoffs with the first release. Treat local and embedded provider integrations as follow-up phases.

[Architecture](architecture.md) defines process boundaries, state, request authorization, memory policy, and provider isolation. This plan defines tasks and evidence required to complete each phase. [AGENTS.md](AGENTS.md) governs workspace changes. [The agent log](agentLog.md) records what has actually been done.

## Interactive Browser preview

Windows preview packaging has its own per-user installer and hosted release manifest. Preview acceptance covers clean installation, shell registration, profile-preserving upgrade and relaunch, and uninstallation with both browsing-data choices. Public distribution still requires hosted release assets and clean-machine verification, including WebView2 bootstrap. The protected beta keeps its separate phase gates.

The separate Windows `luna-browser` executable ships ahead of the protected beta so users can browse public websites with WebView2 and JavaScript. It has a frameless Win32 window, WebView2-rendered tabs and navigation controls, session bookmarks, isolated persistent profiles with a toolbar switcher, separate on-demand InPrivate windows, profile-scoped preferences and history, and **Luna Shields** with EasyList, EasyPrivacy, EasyList Cookie, cross-site cookie controls, HTTPS upgrades, and per-profile `shields_config.json`. The docked Agent panel supports session-only, per-tab chats and bounded browser actions through live model discovery for local `codex`, `antigravity`, or optionally configured `gemini`. Windows desktop smokes cover navigation, Settings, profile persistence and isolation, InPrivate cleanup, Shields blocking and overrides, and earlier live Agent model discovery and routing. The docked-panel harness uses a synthetic provider and loopback survey for repeatable checks of resize, conversational context, form actions, and verification pause and resume. Native Agent acceptance also covers browser-trusted click, keyboard and wheel events, the pointer overlay, same-screen batching, modal interruption, manual verification, editor focus with a partially exposed control, native EditContext typing, and refusal of a fully covered control, and per-provider image capability gating. Fast Mode acceptance uses a Windows loopback form with eight visible fields and a Finish click in one plan. It checks warmed process startup, trusted bulk text entry, native key fallback, and compact observation changes. Live provider acceptance measures first-plan and replan times separately from the browser fixture and verifies the same local process survives the task. Gemini HTTP/2 negotiation and live streaming require credentials and a supported model. The working-set cost of idle providers still needs target-device measurement. Site-specific form compatibility remains a separate acceptance check. Strict cookie acceptance remains open. The strict cookie check must show that WebView2 withholds a saved first-party cookie from the network while preserving it for later use. The request-level protections, hard memory targets, and provider workflow acceptance remain in the numbered phases. [Launch instructions](README.md) · [Interactive browser boundary](architecture.md#standalone-interactive-browser)

## Delivery sequence

| Phase | Estimate | Deliverable |
| --- | --- | --- |
| 0. Engine, privacy, and memory spike | 3â€“5 days | A visible protected reading fixture and measured engine decision |
| 1. Browser shell and official handoffs | 1 week | Manual protected navigation and official provider launchers |
| 2. Request policy, content, and consent | 2â€“3 weeks | Verified exact-request authorization and protected data isolation |
| 3. Memory, tabs, and windows | 1â€“2 weeks | RAM admission, background unloading, and on-demand restoration |
| 4. Local research and agent scheduling | 1â€“2 weeks | Cited research with cancellation and memory-aware multi-window scheduling |
| 5. Windows beta and release verification | 1â€“2 weeks | Installer and release evidence on supported Windows machines |
| 6. Local Codex panel | Estimate after Windows spike | Verified integration with the local Codex runtime |
| 7. Signed-in provider tabs | Estimate after compatibility spike | Optional provider tabs that satisfy the interactive browsing gates |
| 8. Optional provider adapters | Estimate per experiment | Isolated composer, Antigravity ACP, and controlled excerpt sharing if verified |

The first six phases retain the provisional **7â€“11 week** estimate for a solo full-time beta. Re-estimate after Phase 0 if network isolation or memory measurements require replacing the reader or shell. Phase 6 follows the beta. Phases 7 and 8 can be evaluated independently after the protected browser baseline is established.

## Phase 0. Engine, privacy, and memory spike

- **0.1 Create the smallest vertical slice.** Set up the Rust host, trusted shell, reader interface, and a controlled HTTPS fixture. Have the broker fetch one approved document and display its escaped title, text, and links. Record the Windows and WebView2 versions used.
- **0.2 Establish the network boundary.** Disable direct networking for the protected renderer and worker, including child processes. Use interception, disabled active content, and restrictive CSP as additional controls. Compare independent network capture with fixture logs, including DNS. Verify that the single approved load produces no extra request from embedded content.
- **0.3 Test the profile lifecycle.** Start a disposable InPrivate environment where applicable, close its controllers, wait for the runtime to release files, and measure which files were written. Interrupt a run and verify cleanup on startup. Record whether transient files satisfy the privacy requirement.
- **0.4 Inventory memory.** On a supported 4 GB laptop, measure the shell, broker, WebView2 process group, and multiple window baselines. Test how much RAM remains after suspending and closing views. Benchmark a representative local model's startup peak, working set, and safe context size. Verify where Windows Job Object limits apply and record process coverage.
- **0.5 Decide whether to keep WebView2.** Keep the engine only if the protected configuration can satisfy the network, retention, and memory gates. If necessary, repeat the fixture checks with a native text reader and then native chrome. Record evidence and revise the beta estimate if the scope changes.

**Exit gate.** A fixture visibly renders with only the approved request. Process isolation, disk cleanup, and measured memory behavior support the chosen engine or verified fallback.

**2026-12-11 status.** [Phase 0 evidence](docs/phase-0/evidence.md) records the native HTTPS fixture, WebView2 profile recovery, worker confinement probe, and memory measurements. The native reader is the provisional fallback. The exit gate remains open pending independent packet and DNS capture, production process-boundary verification, and memory and inference measurements on a supported 4 GB laptop. Phase 1 remains gated by this evidence. The beta estimate stays provisional until the target-hardware and containment checks establish the scope of the fallback.

## Phase 1. Browser shell and official handoffs

**Preparation while Phase 0 is open.** Develop the browser layout, keyboard commands, and manual test experience against bundled fixtures, and exercise the standalone official handoff prototype independently. [Browser UI implementation plan](docs/browser-ui-implementation-plan.md) defines the interface, sequence, and manual acceptance tests. Production protected navigation still requires the Phase 0 evidence and the applicable Phase 2 broker and policy checks before it is enabled.

The Windows fixture shell is available with `cargo run --locked --features fixture-ui --bin luna-ui`. It starts with a blank tab, reads two bundled pages, and exercises consent, cancellation, and restore without network access or a test certificate. Its local profile stores explicit bookmarks and a reading-text preference. Agents previews fixed official destinations, with an explicit launch mode for the default-browser handoff check. [Fixture acceptance and evidence](docs/browser-ui-implementation-plan.md#manual-acceptance-checklist)

- **1.1 Build trusted chrome.** Put a horizontal tab strip above the navigation toolbar and address bar. Add standard Windows window controls, familiar browser shortcuts, a Protection panel, and a collapsible Agents panel. Verify keyboard and mouse flows in the fixture shell before connecting the production broker. Keep privileged commands scoped to the local trusted interface.
- **1.2 Connect manual navigation.** Route typed addresses and clicked links through the Rust controller. Show loading, failed, blocked, and unsupported page states. Use session-only history and reuse a retained document when available.
- **1.3 Manage local browser state.** Implement preferences and explicit bookmarks. Disable password autosave and autofill. Give each protected session independent state and handle renderer failure without losing its compact tab records.
- **1.4 Add provider launchers.** Offer Local research, ChatGPT, Codex Cloud, ChatGPT plugins, Google Antigravity, and a ChatGPT usage link. Open fixed official destinations in the system browser, label the expected execution location, and show the supported desktop fallback where required. Launch arguments carry only the official destination.
- **1.5 Check representative workflows.** Use a permitted test account for one Codex Cloud fixture task and one read-only action in each selected available plugin. Start with GitHub, Google Drive or Gmail, and Canva where available. Record whether each workflow works on the web, requires the desktop, or is unavailable. Check account and workspace restrictions without transferring any protected browser state.

**Exit gate.** Users can browse a supported public page, recover from a renderer failure, and open provider workflows without leaking current tab content, query values, credentials, or workspace paths.

## Phase 2. Request policy, content, and consent

**Current status.** The consent and broker components, bounded reader, document-scoped links, and native fixture consent and Protection controls are implemented. Protected public navigation remains disabled while the Phase 0 gate is open. The HTTPS transport can be tested independently through synthetic endpoints. Release TLS trust, production shell integration and cancellation, and independent network and process-isolation evidence remain open. See [Phase 2 evidence](docs/phase-2/evidence.md).

- **2.1 Define approved requests.** Bind each approval to an exact URL, tab, HTTP method, and run where applicable. Expire approvals after use or cancellation and check them immediately before dispatch. Make a typed URL or explicit click authorize that exact document.
- **2.2 Validate destinations and redirects.** Permit public HTTPS GETs only. Validate the resolved address and actual peer connection against the public-network rules. Require new approval for every changed redirect destination, including same-origin redirects. Display any query string the user is authorizing and strip fragments before sending.
- **2.3 Build requests at the broker.** Allowlist headers, disable cookies, ignore Set-Cookie on all responses, and prohibit authorization headers, referrers, stable identifiers, and request bodies. Implement cancel-before-dispatch and classify policy failures for the UI.
- **2.4 Bound and sanitize content.** Limit download, decompression, and parser inputs. Build a locally generated reading view from escaped text and link records. Drop scripts, editable content, forms, images, frames, styles, fonts, and automatic fetch or navigation triggers.
- **2.5 Scope history, cache, and link IDs.** Derive optional cache partitions from trusted session and origin state. Keep validators inside their partition. Issue opaque link IDs for the current document and run, then reject stale or ambiguous IDs. Clear cache partitions when sessions end.
- **2.6 Explain policy decisions.** Show the destination and a short explanation for blocked requests or stripped active content in trusted chrome. Keep this panel in session memory and omit sensitive query values.
- **2.7 Run isolation fixtures.** Check allowed, denied, expired, revoked, and canceled approvals. Exercise tracking attempts, private-address resolutions, same-origin and cross-origin redirects, and clients attempting direct renderer or model network access. Use sibling and unrelated HTTPS sites with synthetic cookie and cache markers to check reads, writes, deletion, and restart behavior.

**Exit gate.** Independent network capture and server logs show only explicitly approved protected document requests. Protected requests carry zero cookie headers. Stale links and cross-partition access fail.

**Gate status.** Open. Synthetic TLS server observations and stale-link checks passed. The broker has no response cache or validators, so protected history is limited to owned in-memory tab records. Independent packet and DNS traces and production process isolation remain required.

## Phase 3. Memory, tabs, and windows

**Offline preparation while earlier gates remain open.** The standalone admission policy can be exercised with synthetic measurements and does not enable protected browsing. Its initial Low Memory ceiling is a provisional test threshold, not evidence that release targets have been met. An offline single-window tab lifecycle model exercises bounded records, eviction selection, and stale restore rejection. Integration with complete process inventory, real allocations, operating-system pressure signals, and a protected tab shell remains gated and unverified.

- **3.1 Measure app-owned memory.** Track the shell, broker, WebView2, model, and future provider subprocesses as one budget. Deduplicate process IDs and track resident working set and private commit independently. Use independent traces for verification and apply OS commit limits where Phase 0 verified coverage.
- **3.2 Admit work before allocating.** Reserve memory for views, network buffers, parsed documents, restores, and workers. Bound caches, parser allocations, request concurrency, and history. Queue or decline work that cannot fit under the **4 GB app-wide ceiling**.
- **3.3 Implement Low Memory mode.** Auto-select it on machines with 4 GB installed or less. Use one live protected reading view and one restore at a time. Start with **512 MiB steady-state** and **768 MiB controlled-workload peak** targets. Listen for Windows pressure, reclaim immediately, and wait for sustained recovery before raising limits.
- **3.4 Unload inactive tabs in RAM.** Prefer expired cache entries and eligible tabs with the least recent focus. Briefly suspend a hidden view with headroom. Under pressure, save title, exact URL, bounded history, and reading position in a compact in-memory record before detaching the view and dropping large buffers. Invalidate the previous document's links.
- **3.5 Restore only on demand.** Use a retained document when available or show **Reload to restore** and follow the original consent path. Recover the reading position when the reload completes. Keep the resume record if offline or reload fails. Discard stale results after navigation, selection changes, or tab closure.
- **3.6 Park idle windows.** Keep the selected tab, tab records, and placement for the session. Release each parked window's views and restore it through the window switcher when memory permits. Protect visible work, tabs needed by an active run, and work that could lose progress.
- **3.7 Test unload and recovery.** Exercise a 50-tab protected session, repeated unloading, history restoration, changed pages, rapid switching, offline failures, and window parking. Use traces to confirm memory is reclaimed and check disk for protected tab data.

**Exit gate.** Unloading releases measured RAM, on-demand restore preserves available reading state, and app behavior stays responsive under pressure. A missing document fetches only through normal approval.

## Phase 4. Local research and agent scheduling

- **4.1 Integrate the offline worker.** Evaluate llama.cpp with a locally installed GGUF model. Start it on demand in a restricted process and pass bounded observations over local IPC. Deny browser profile access and outbound networking. Release the worker when idle or at an eligible safe point.
- **4.2 Run the research loop.** Observe the current page, validate typed proposals, show user-approved destinations, and observe again after allowed navigation. Start with five pages, twelve actions, and ninety seconds from admission per run. The model can propose eligible link IDs and cannot create URLs or request data.
- **4.3 Build the research UI.** Show proposed destinations, live activity, Stop, failure and timeout states, and citations to pages actually visited. Keep browsing available when inference fails or the model cannot fit. On cancellation, block the next action and discard results from requests already dispatched.
- **4.4 Schedule one active agent.** Enforce a ceiling of **three to five active app windows** total, including the agent's window. Start with three in Low Memory mode. Permit four or five with sustained headroom and reduce below three under severe pressure. Recheck when concurrent runs drop to one. Park eligible idle windows or queue opens and agent starts that cannot meet the limit.
- **4.5 Schedule concurrent agent work.** Admit at most one run per window and reserve memory for each run's model context, browser state, and tools. On a 4 GB machine, allow one local inference turn at a time. Prioritize foreground and admitted work, then consider queued requests that fit. Show queue and pause status, cancel from any state, and pause local work only at a verified safe boundary. Keep approvals, observations, and results scoped to their owning runs.
- **4.6 Verify scheduling and cancellation.** Start with more than five windows. Exercise three-, four-, and five-window ceilings, severe pressure, queueing, safe pause and resume, cancellation, and switching to a parked window. Use a replayable worker and a supported local model. Check isolation between simultaneous runs and confirm a new run can follow a timeout without restarting.

**Exit gate.** The user can run a bounded multi-page research task with citations and timely Stop. The scheduler enforces memory and window limits, keeps queued runs cancelable, and preserves unsaved work.

## Phase 5. Windows beta and release verification

- **5.1 Package and install.** Add an installer, runtime detection, and Evergreen WebView2 distribution if retained. Smoke-test install, launch, manual navigation, provider handoff, one research run, and uninstall on a clean machine. Repeat when the app or runtime changes.
- **5.2 Measure release memory.** Trace startup, a 50-tab session, rapid switching, restore, background pressure, and supported agent work. Run the suite on a physical supported Windows 11 laptop with 4 GB installed and on a larger machine that can exercise the app-wide ceiling. Record peak app RAM, private commit, and paging. Check the 512 and 768 MiB Low Memory targets and confirm the default page file does not see sustained paging during the controlled workload.
- **5.3 Verify privacy and recovery.** Repeat the outbound, cookie, cache, and worker isolation suites. Check seeded markers after exit, cancellation, forced termination, and startup cleanup. Verify no protected run content persists in app files and that saved bookmarks remain available.
- **5.4 Evaluate research quality.** Run 20 documentation, comparison, and troubleshooting scenarios. Require at least 16 passing scenarios against correctness and citation-support criteria. Every citation must resolve to a URL actually visited during that run.
- **5.5 Record release evidence.** Capture Windows, app, engine, and model versions, test results, and remaining limitations. Recheck provider handoffs while signed out and verify behavior when account or workspace features are disabled.

**Exit gate.** All release checks pass for the supported configuration. Keep optional modes disabled if they cannot demonstrate the same relevant isolation and memory guarantees.

## Phase 6. Local Codex panel

- **6.1 Prototype the App Server connection.** Start a compatible local Codex App Server over stdio from Rust. Use Codex-managed sign-in through the system browser. Translate only typed commands and events across the trusted UI bridge.
- **6.2 Implement a narrow local workflow.** Use an explicitly selected Windows workspace. Show streamed output, permissions, interruption, logout, rate-limit information when available, and a usage settings link. Keep workspace and credential storage inside the isolated runtime. Require an explicit choice before switching to separately billed API usage.
- **6.3 Verify Windows behavior.** Use a disposable project to test a new thread, an approved edit, denied permissions, cancellation, restart, quota errors, and cleanup. Seed other workspaces and browser profiles with synthetic markers. Verify process isolation and memory admission for the runtime and child tools.
- **6.4 Check plugin and tool support.** Keep plugin management on the official client while App Server management methods are under development. Test each supported plugin or configured MCP server against the intended workspace before exposing it.

**Exit gate.** A local task works in the authorized folder with verified filesystem boundaries, scoped state, and acceptable memory. Keep the official Codex client available as fallback.

## Phase 7. Signed-in provider tabs

- **7.1 Map an interactive site's needs.** Identify the provider's supported sign-in path, active content origins, cross-origin redirects, cookie behavior, downloads, and streaming requirements.
- **7.2 Prototype a separate profile.** Keep its tabs, credentials, data controls, downloads, and bridge permissions isolated from protected browsing. Verify that the engine can enforce the architecture's host and request rules for that specific workflow.
- **7.3 Test sign-in and restoration.** Use synthetic data to test OAuth return navigation, logout, clear-data, streaming, and a representative plugin. Check whether a tab with unsaved work, a live task, or a download can safely unload. Verify actual memory use and disk behavior.

**Exit gate.** Release only the embedded workflows with verified provider support, isolation, storage, and memory behavior. Use the official handoff for workflows that need unsupported capabilities.

## Phase 8. Optional provider adapters

- **8.1 Evaluate the ChatGPT composer.** Check Sign in with ChatGPT eligibility and any required distribution approval. Request the user's plan-usage grant separately and route explicitly submitted text through supported Responses API calls. Test cancellation, revoke, quota, billing selection, and disclosed storage. Keep official conversations and plugins on their supported surfaces.
- **8.2 Evaluate Antigravity ACP.** Connect to the local ACP process through stdio only. Use an empty workspace and verify process-level file, command, browser, and memory restrictions independently of tool permissions. Test account, cancellation, sign-out, and runtime storage behavior.
- **8.3 Prototype selected excerpt sharing.** Use a local read-only stdio MCP server for Codex. Preview the excerpt from a previously approved public page, label off-device sharing, and require explicit consent. Bind the grant to the selected run, expire it on use or cancellation, and test attempted reuse and profile access.
- **8.4 Evaluate supported desktop browser control.** If required by a workflow, test ChatGPT Computer Use on an isolated synthetic window. Verify that the test window can be controlled without crossing into protected state. Keep the official extension path for supported external browsers.

**Exit gate.** Each experiment earns its own release decision. Test account behavior, memory use, traffic, and storage independently before enabling an adapter.

## Later work

Use beta evidence to prioritize richer reading layouts and additional platforms. Revisit Chromium Embedded Framework or Servo only when product requirements or measured engine limits justify the change. Use the standalone Interactive Browser preview to evaluate general compatibility. Site-specific signed-in integrations and interactive request-level consent require separate release verification.


