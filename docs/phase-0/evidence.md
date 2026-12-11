# Phase 0 evidence

Recorded 2026-12-11 on Windows 26H2 build 26300.10248 with WebView2 158.0.4370.61. Windows reported 16,873,545,728 bytes of usable physical RAM. The required 4 GB laptop was unavailable in this session.

| Task | Observed result | Remaining gate |
| --- | --- | --- |
| 0.1 Native vertical slice | The visible Win32 reading control displayed the expected fixture text and one link. The fixture journal recorded exactly one TLS `GET /reading` with the expected headers. | Pair the test with independent capture in 0.2. |
| 0.2 Network boundary | The native reader contains no browser runtime or network-capable content. The separate synthetic WebView2 probe disabled scripts, host objects, web messaging, extra navigation, and intercepted web resources. The no-capability AppContainer worker and child made no successful connection to a loopback listener that accepted the trusted control. | Independent packet and DNS capture. Verify deployed process isolation for the selected reader and actual model worker, including their children. Windows returned access denied for Packet Monitor and DNS ETW in this session. |
| 0.3 Profile lifecycle | WebView2 confirmed InPrivate and the assigned disposable profile. Both controllers closed, the inventoried runtime processes exited, and the host removed the profile. An interrupted run exited with code 9 and left a profile. The next launch removed it and completed a fresh run. | The clean run left 135 files totaling 6,212,992 bytes before deletion. These included indexes, preferences, and History and Login Data databases. No content-retention audit or evidence outside the disposable directory was collected. The native fixture creates no WebView2 profile. |
| 0.4 Memory and isolation | Collected working set and private commit on this Windows host. The controlled worker and child passed a Job Object allocation test. A separate offline model benchmark completed. | Repeat on the 4 GB target with WPR and WPA for process coverage and pressure behavior. Verify the real worker and WebView2 Job Object compatibility if that engine is reconsidered. Determine the safe model context under the combined app workload. |
| 0.5 Engine choice | Use native Win32 controls for the protected fixture. Keep WebView2 as a synthetic comparison until its process-level network and retention requirements can be demonstrated. | The native fallback remains provisional until the exit gate passes. Phase 1 stays gated. |

## Browser and worker memory

Numbers are bytes. Working sets are summed over unique process IDs from WebView2 and the Rust host. Shared resident pages can be counted more than once. The 2.5-second stage samples describe the settled probe, with startup peaks available only for the native smoke. The native fixture broker and shell share a process. The test server is excluded from app memory, as is the separately measured local model.

| Sample | Working set | Private commit |
| --- | ---: | ---: |
| Native shell before approval | 11,870,208 | 1,900,544 |
| Native shell and broker after load | 17,866,752 | 2,064,384 |
| WebView2 probe host before initialization | 10,072,064 | 1,708,032 |
| One WebView2 view | 323,260,416 | 138,596,352 |
| Two WebView2 views | 381,325,312 | 165,810,176 |
| Second view suspended | 383,389,696 | 165,744,640 |
| Second view closed | 327,409,664 | 139,755,520 |
| All WebView2 views and processes closed | 20,803,584 | 3,092,480 |

The native fixture peaked at 18,026,496 bytes of working set. WebView2 reported successful suspension, and the sample after closing the second view reclaimed 55,980,032 bytes of working set compared with the suspended sample. The restricted worker and child each committed 4 MiB and failed to commit 96 MiB inside a 64 MiB Windows Job Object. Job accounting reported four total processes. The probe directly checked the two test binaries' AppContainer tokens and job membership. [WebView2 runtime process guidance](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-related-events) · [Windows Job Object limits](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_extended_limit_information) · [AppContainer launch guidance](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer)

## Local model comparison

Used CPU-only llama.cpp b13146 and the official SmolLM2-360M-Instruct Q8_0 GGUF. Both downloads matched their published SHA-256 checksums. The benchmark used two threads, a batch and microbatch of 128, memory mapping, and synthetic token input. The one-token workload approximates startup. The largest working set reflects the Windows process peak sampled during the run. Private bytes are the largest sampled value. These measurements came from a standalone benchmark process outside the synthetic worker's AppContainer. They do not establish an operational context limit for a 4 GB laptop. [llama.cpp b13146](https://github.com/ggml-org/llama.cpp/releases/tag/b13146) · [Official model files](https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct-GGUF/tree/main)

| Workload | Peak working set (bytes) | Largest sampled private bytes | Elapsed |
| --- | ---: | ---: | ---: |
| Startup and one token | 431,071,232 | 89,239,552 | 0.36 s |
| 480 prompt + 32 generated tokens | 447,533,056 | 127,733,760 | 3.12 s |
| 992 prompt + 32 generated tokens | 468,725,760 | 148,963,328 | 5.65 s |
| 2,016 prompt + 32 generated tokens | 511,148,032 | 191,922,176 | 16.29 s |

## Reproduce on Windows

Run from the checkout root in a normal interactive Windows session with the Rust MSVC toolchain and WebView2 runtime. The PowerShell scripts write synthetic evidence under the ignored `evidence/` directory. Use `-Manual` with the native script to approve the displayed URL by hand and inspect the page before closing it.

```powershell
cargo test --locked
cargo build --locked --bins
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\docs\phase-0\verify-native.ps1
.\target\debug\luna-worker-probe.exe
.\target\debug\luna-webview-probe.exe --interrupt  # Expected exit code 9
.\target\debug\luna-webview-probe.exe
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\docs\phase-0\measure-model.ps1 -BenchmarkExe 'path\to\llama-bench.exe' -Model 'path\to\model.gguf'
```

For the remaining network gate, capture loopback and external interfaces using a loopback-capable Windows packet capture and run the DNS Client ETW provider under an account with trace permissions. Collect a no-approval baseline, the approved load, and the isolated worker run. Correlate the Rust, renderer, worker, and child PIDs and timestamps with both the trace and the fixture logs. Use a positive DNS and TCP control to establish capture coverage. Look for extra connections or queries, including attempts to load any resource marker in `fixtures/reading.html`. Keep captures local. [Packet Monitor](https://learn.microsoft.com/en-us/windows-server/networking/technologies/pktmon/pktmon) · [Event trace session creation](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/logman-create-trace)

On the 4 GB target, repeat the browser workloads and benchmark with WPR to correlate process lifetimes, resident memory, private commit, and paging. Test startup, suspension, closure, and an inference run with the chosen reader open. Compare the browser workload to the 512 MiB steady-state and 768 MiB controlled-workload targets, and record system headroom before selecting a context limit. [Windows memory profiling](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/memory-footprint-optimization)
