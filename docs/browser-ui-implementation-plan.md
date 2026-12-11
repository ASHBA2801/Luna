# Luna browser UI implementation plan

Give Windows testers a familiar way to open tabs, enter addresses, follow links, go back, and find text. Use Chrome and Brave as the primary layout references, Firefox for keyboard navigation, and Edge for a tools panel that can sit alongside the page. Luna will have its own visual identity, with Windows window controls, distinct tab shapes and colors, and an unambiguous **Protected reading** indicator.

The current executable presents a native approval button and a read-only text control for one synthetic HTTPS fixture. Tab lifecycle and request approval are offline Rust components. The provider launcher is a separate window. The first deliverable is a browser-shaped manual test build with deterministic fixtures. Public navigation requires the evidence and broker checks defined in the [implementation plan](../IMPLEMENTATION_PLAN.md) and [architecture](../architecture.md). [Current prototypes](../README.md) · [Phase 0 evidence](phase-0/evidence.md)

## Reference patterns

| Browser | Pattern to adopt in Luna |
| --- | --- |
| Chrome | Use a horizontal tab strip with a visible new-tab button, a prominent address field, and familiar tab and navigation shortcuts. [Desktop tab management](https://support.google.com/chrome/answer/2391819?co=GENIE.Platform%3DDesktop&hl=en) · [Keyboard shortcuts](https://support.google.com/chrome/answer/157179?hl=en) |
| Brave | Put a clear site-level protection control beside the address field. Luna's panel explains what the controller allowed or blocked for the current tab. [Site-specific Shields controls](https://support.brave.app/hc/en-us/articles/360023646212-How-do-I-configure-global-and-site-specific-Shields-settings) |
| Firefox | Group keyboard focus by tab strip, toolbar, and page. Support `Tab`, `Shift+Tab`, arrows within control groups, and `F6` to move between regions. [Keyboard access to toolbar controls](https://support.mozilla.org/en-US/kb/access-toolbar-functions-using-keyboard) |
| Edge | Give Agents a dismissible panel alongside reading content, with a toolbar action and visible close button. The panel opens only when requested. [Side-by-side tools](https://learn.microsoft.com/en-us/microsoft-edge/web-platform/sidebar) · [Keyboard shortcuts](https://support.microsoft.com/en-us/edge/keyboard-shortcuts-in-microsoft-edge) |

## Window and interaction design

```text
 Luna       [New tab ×] [Fixture article ×] [+]        Windows controls
 [Back] [Forward] [Reload] [ Address                ] [Protection] [★] [Agents] [⋯]
 ┌──────────────────────────────────────────────┬─────────────────────┐
 │ Page, local new tab, or navigation message    │ Agents, when open   │
 │                                              │                     │
 └──────────────────────────────────────────────┴─────────────────────┘
```

- **Tabs and toolbar.** Show the active tab with a shape and contrast cue, a title, a close button, and distinct loading and unloaded indicators. Keep **New tab** and the active tab reachable when the strip overflows. Put **New tab**, **Bookmarks**, and **Settings** in the menu as their commands land. Use standard Windows resize, maximize, and snap behavior. Collapse Agents before the address field or reading area becomes unusable. Keep Protection and pending consent reachable at narrow widths.
- **Start and read.** Open to a local new tab with address focus. In the test build, add **Open test pages** and a persistent **Test mode** label. Give the reader selectable, wrapping text, a clear heading, and keyboard-focusable links from the parsed document. `Ctrl+F` searches the current inert document locally and reports match position. Show a link's destination on hover and keyboard focus in trusted UI, with query values shown only when needed for consent.
- **Navigate.** Keep editable address text and the committed page address distinct. `Escape` reverts an unsubmitted edit. Accept HTTPS and normalize a bare hostname to HTTPS before dispatch, with the actual destination visible in the trusted UI. Ambiguous input gets **Enter an HTTPS address**. Suggestions, if added, use local bookmarks or current-session data. Typing, focusing, opening a blank tab, and switching tabs send no request. Back and Forward reuse a retained document when available. A cache miss or unloaded tab offers **Reload to restore** and follows normal approval on an explicit action.
- **Consent and status.** Explicitly opening a typed address or displayed link authorizes only that exact read under the controller's policy. Put changed redirect destinations, including same-origin changes, and query strings that need separate confirmation in a trusted, tab-scoped prompt. Display the exact normalized destination and query at approval, with **Continue** and **Cancel**. The Protection panel reports host and reason without query values. Keep the current document visible where possible and use actionable states for blocked, failed, canceled, unsupported, and unloaded pages. Swap Reload for **Stop** while loading. Cancel undispatched work and ignore late results for a stopped, closed, or superseded request.
- **Agents and bookmarks.** Keep Agents closed by default. Use the existing fixed provider choices with a clear **Opens in your default browser** label and the execution location. Show **Local research** as unavailable until its integration is ready. Open a saved bookmark through the same controller path as a link. Saving a bookmark is an explicit action. Only preferences and explicitly saved bookmarks are durable in the protected UI.

| Windows shortcut | Expected behavior |
| --- | --- |
| `Ctrl+L` or `Alt+D` | Focus and select the address. |
| `Ctrl+T`, `Ctrl+W` | Open a local tab or close the active tab. Closing selects a neighbor. Closing the last tab closes the window. |
| `Ctrl+Tab`, `Ctrl+Shift+Tab` | Cycle through tabs in either direction without starting a fetch. |
| `Alt+Left`, `Alt+Right` | Navigate the current tab's history. Disable the corresponding control when unavailable. |
| `Ctrl+R` or `F5`, `Esc` | Reload through normal consent. Escape dismisses the active prompt or address edit first, or stops an in-flight load when neither is active. |
| `Ctrl+F`, `Ctrl+D` | Find text in the current reader or explicitly save a bookmark when available. |
| `F6`, `Shift+F6` | Cycle in either direction through the tab strip, toolbar, reading area, and Agents when open. Restore focus to the invoking control when a panel or prompt closes. |

## Build sequence

| Milestone | Implementation and dependency | Completion evidence |
| --- | --- | --- |
| **A. Windows fixture shell** | Start with the existing Win32 host in `src/window.rs`, available under a development-only launch path. Keep native window controls and start with native, accessible controls. Define typed UI actions and render trusted controller state. Build the tab strip, toolbar, new tab, and reader using bundled documents and a deterministic fixture controller. Model blank tabs without inventing a web URL. | Start the test build without a certificate or network connection. Use keyboard and mouse to open, switch, and close tabs, enter fixture addresses, and read two linked documents. |
| **B. Repeatable manual QA** | Add scripted outcomes for redirects, blocks, failures, unsupported pages, cancellation, delayed results, and unloaded tabs. Document one test-build launch command and supply sample URLs and expected results from the local new tab. Keep the existing loopback HTTPS smoke path for the real one-request integration check. Fixture addresses resolve only to bundled scenarios in the UI test build. The loopback transport stays fixed to the approved fixture and test certificate. | Complete every fixture flow below through the same visible controls. Capture test-mode screenshots and the request-count results. Exercise both keyboard and pointer paths. |
| **C. Connect the real controller** | Start production entry points only when the Phase 0 route and applicable Phase 2 controls are verified. Reuse `src/request_policy.rs` for its existing exact, expiring, one-use approval primitives. Keep method, peer, and redirect checks in the broker and controller. Adapt `src/tabs.rs` for ordered tabs, blank state, a history cursor, and restore generations without making the view the owner of sessions. Render only the active document and release inactive views according to the Phase 3 admission and unload policy. | Repeat the relevant fixture tests against the approved production route under independent tracing. Evidence includes cache-hit behavior, redirects, cancellation, stale responses, the Low Memory workload, and session cleanup. |
| **D. Integrate local controls and handoffs** | After the fixture shell is in place, add bookmark storage and settings, the Protection details panel, and Agents routes. This work can proceed alongside C using fixture or stub states. Reuse the fixed destination enum in `src/providers.rs` and the existing Windows launch path. Connect local research status only after its controller is ready. | Verify durable settings and bookmarks, memory-only history, and user-initiated opening of the fixed provider URL with zero protected context. Keep account-specific checks in Phase 1.5. |

After the first usable build, add drag reordering, reopen-closed-tab within the current session, and optional vertical tabs if manual testing shows a need. Test basic horizontal tab overflow first. Live web suggestions, provider web embeds, and interactive site support are outside this UI milestone.

## Manual acceptance checklist

Run the offline fixture build from the repository root with `cargo run --locked --features fixture-ui --bin luna-ui`. The local New tab lists the test addresses. Menu also opens any scenario, unloads the current page, adds 50 test tabs, and releases queued results. Protection displays simulated dispatch, query, redirect-target and ignored-result counts without query values.

Use `Ctrl+D` or **Bookmark** to save the committed address. Open saved entries from **Menu → Bookmarks**. Change reading text from **Menu → Settings**. The development profile is stored under `%LOCALAPPDATA%\Luna\FixtureUi`. Pass `-- --profile <directory>` to the launch command for a separate test profile. Agents is closed at startup and uses offline previews. Pass `-- --official-handoffs` to the launch command for a deliberate default-browser launch, or pass `-RealHandoff` to the Windows test harness for the separate handoff check.

On an unlocked desktop, build with `cargo build --locked --features fixture-ui --bins` and run `powershell -NoProfile -File docs/browser-ui/verify-fixture.ps1`. The harness uses keyboard and pointer input and saves cropped fixture-window captures under `evidence/browser-ui/`. Keep the fixture window in the foreground while it runs. Run the separate HTTPS boundary check with `powershell -NoProfile -File docs/phase-0/verify-native.ps1`.

**2026-12-11 fixture evidence.** On Windows 26H2 build 26300.10248 at 125% scaling (DPI 120), the harness passed keyboard and pointer checks for tab overflow, address editing, linked documents, Find, retained and evicted history, query and redirect consent, Stop, late completion and recovery. It captured normal and narrow windows. Canceled query and redirect targets each recorded zero dispatches. Approved query and redirect targets each recorded one dispatch. Two late results were ignored. The separate HTTPS smoke recorded one approved loopback GET with no unexpected headers. Narrator, high contrast, unprompted first use, and the 100%, 150%, and 200% matrix remain pending.

The same harness verified consent at narrow width, focus movement and restoration, the offline Agents panel and disabled Local research, and an explicit bookmark and large-text setting surviving restart. The restart opened a fresh session, and opening the saved query bookmark triggered normal consent. The address and reader names were available through Windows Active Accessibility. The PowerShell UI Automation client did not return those custom edit names. The separate handoff run confirmed that Windows accepted the fixed ChatGPT URL. Account workflows remain in Phase 1.5. [Microsoft Win32 accessibility naming guidance](https://learn.microsoft.com/en-us/accessibility-tools-docs/items/win32/edit_name)

Record the build, Windows version, DPI, test route, expected and actual result, and any accessibility issue. Run the fixture matrix before each browser shell handoff. Use a typical laptop window and a narrow snapped window at 100%, 150%, and 200% scaling. Treat these as planned tests until evidence is recorded.

| Scenario | Steps and expected result |
| --- | --- |
| First use | Ask someone familiar with Chrome or Brave to open a tab, enter a supplied fixture address, follow a link, go Back, and close the tab without guidance. Record any missed control or unexpected result. |
| Tab isolation and overflow | Open 50 fixture tabs using injected fixture data or test commands and navigate independently in two. The strip keeps the selected tab and **New tab** reachable. Closing one tab leaves the other's history and content intact. |
| Address and history | Enter a bare fixture hostname, edit and cancel an address, then navigate Back and Forward through two documents. Start with a retained page and repeat with an evicted one. The retained page needs no request and the evicted one offers a deliberate restore. Invalid input gives a recovery message. |
| Approval and redirect | Open a fixture URL containing a query and then a fixture that changes the destination, including on the same origin. Check that the exact destination appears before redirect or query confirmation as applicable. Cancel one and continue the other. The fixture recorder shows zero dispatches to the canceled destination and one to the approved destination. Check that Protection details omit query values. |
| Stop, failure, and restart | Stop a delayed load, switch or close its tab, then release the delayed completion. Late content never replaces the current page. A failed or unsupported load offers an appropriate next action. After restart, saved preferences and bookmarks return and the prior protected session does not. |
| Reader and accessibility | Use `F6`, `Tab`, arrows, `Enter`, and `Escape` to operate every region, follow a link, open and dismiss the Protection and Agents panels, and find text. Confirm visible focus, readable status labels, high-contrast colors, and expected focus restoration. Use Windows Narrator to check control names and selected, disabled, and loading states. |
| Handoffs | Use fixture stubs in the offline run. In the separate real launch check, choose an official provider. The system browser receives only its fixed URL, with no document, address, query, credential, or workspace context from Luna. |
| Real request boundary | Use the existing loopback smoke script to prove the single approved fixture GET at the server. Record separate Phase 0 and Phase 2 packet and DNS evidence before any live protected browsing is enabled. UI scenarios driven by scripted events verify UX behavior only. |

The fixture build is ready for routine manual testing once the checklist's fixture scenarios pass with keyboard and mouse. Protected browsing remains a separate release gate with the isolation, storage, and 4 GB hardware evidence in the [main plan](../IMPLEMENTATION_PLAN.md).
