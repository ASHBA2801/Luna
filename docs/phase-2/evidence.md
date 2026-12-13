# Phase 2 evidence

[Implementation plan](../../IMPLEMENTATION_PLAN.md) · [Architecture](../../architecture.md) · [Agent log](../../agentLog.md)

## Verified on the Windows development host

| Task | Evidence |
| --- | --- |
| 2.1 Consent | Tests cover exact destination, query, tab and run matching, cancellation, expiration and single use. The broker constructs only a GET, checks consent before resolving the destination and consumes it before dispatch. |
| 2.2 Destinations | Tests reject private and reserved address examples and mixed public/private answers. The connector can resolve only the approved host to the pinned address. A loopback TLS test uses a fixture certificate and checks the reported peer. Changed same-origin and cross-origin targets are returned for fresh consent. |
| 2.3 Headers | The native loopback smoke observed a single GET. A second TLS fixture observed six expected GETs across the first host, a sibling and an unrelated host. It saw only Host and Accept, including after responses set synthetic cookies and validators. |
| 2.4 Content | Both the broker and parser cap input at 64 KiB. Encoded responses are rejected before decoding. Tests cover an oversized chunked response, an encoded response and HTML containing tracking and editable markup. The reader renders plain text or locally escaped HTML. |
| 2.5 Links and history | Tests reject a link ID from another tab and after navigating away and restoring history. The broker keeps no response cache or validators. Fixture history is bounded and held in each tab's memory. |
| 2.6 Trusted UI | Automated controller tests cover query and redirect consent, canceled dispatch and late results. The separate Protection panel displays the host, policy reason or omitted-content notice. Exact queries are shown on the consent control. |
| 2.7 Isolation | The synthetic AppContainer worker and its child could not connect to the loopback listener. A trusted control connected, and the Job Object enforced its commit limit. This uses the synthetic worker rather than the planned inference runtime. |

## Open release gate

Windows denied access to both Packet Monitor and the DNS Client ETW trace. The development host reported 16,873,545,728 bytes of physical RAM. The required supported 4 GB device was unavailable. Release trust roots, protected shell integration and cancellation, the actual inference process tree, and independent packet and DNS evidence still need verification. Protected public navigation remains disabled.

The native reader smoke passed. The browser UI harness timed out twice while waiting for the fixture window to become the foreground window. Its desktop input checks did not run in this verification pass.

To reproduce the local checks, use the locked Cargo dependencies and run the following in PowerShell.

```powershell
cargo test --offline --locked --all-features
cargo clippy --offline --locked --all-targets --all-features -- -D warnings
cargo build --offline --locked --all-features --bins
./docs/phase-0/verify-native.ps1
./docs/browser-ui/verify-fixture.ps1
./target/debug/luna-worker-probe.exe
```

The [Phase 0 evidence](../phase-0/evidence.md) documents the independent capture procedure and positive controls. Apply that procedure to the selected renderer, real model worker and their descendants when the production path is ready.
