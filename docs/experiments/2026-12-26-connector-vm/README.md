# Connector VM runtime: QuickJS vs Luau (2026-12-26)

Microbenchmarks comparing the two embeddable JS runtimes considered for the
in-node connector runtime (`runtime/crates/mundus-connectors`). The runtime
shipped is QuickJS; this note records the numbers behind that choice.

**Read these as synthetic single-machine Windows microbenchmarks, not
production measurements. No security audit was performed.**

## Results

Medians over the raw samples committed next to this note (`samples.json`,
`json-samples.json`).

| Metric | QuickJS | Luau | Notes |
| --- | --- | --- | --- |
| VM memory, one VM | 240 KiB | 664 KiB | private-bytes delta of a 1-VM process vs the zero-VM baseline of the same executable |
| 50k records, compute per round | 24.42 ms | 14.56 ms | 1 VM × 50000 rows; array creation, conversion and sum inside the script; all sums checked |
| Peak RAM, 50k records | 20.20 MiB | 38.74 MiB | peak working set of the whole process (startup plus all rounds) |
| JSON round-trip, 10k records | 16.85 ms | 12.57 ms | Luau direct streaming adapter; via intermediate `serde_json::Value` Luau takes 22.06 ms |
| JSON round-trip, 1k records | 1.53 ms | 1.20 ms | same adapters; Luau via `serde_json::Value` takes 1.91 ms |
| Standalone release binary | 1.18 MiB | 1.58 MiB | `cargo build --release` of the standalone harness executables |

Additional context from the same samples: VM creation plus script compilation
("startup") for one VM measured 438 µs (QuickJS) vs 572 µs (Luau); the
process-to-READY wall time (which includes Windows process launch) was
5021 µs vs 5442 µs.

## Methodology

- Machine: Windows x64, Ryzen 5 5600X. Standalone release binaries built with
  `cargo build --release` in the respective harness projects; no product code
  was changed. All inputs are synthetic.
- `measure.py` alternates engine order in 10 pairs of new processes per
  setting and drops pair one. Each VM gets its own runtime and script; only
  the first VM runs the timed rounds. READY includes VM creation and script
  compilation, excluding Windows launch.
- `samples.json` keys encode VM count and rows (for example `1-50000` is one
  VM over 50000 rows). Each row gives: startup µs, process-to-READY µs, mean
  µs per round within that process, then Windows PrivateUsage, WorkingSetSize,
  PeakWorkingSetSize and PeakPagefileUsage in bytes, before and after the
  rounds. The zero-VM baseline (`0-0`) is per executable. The report uses
  medians.
- JSON workload: synthetic workout sets with every output checked.
  `json-samples.json` holds 30 timed calls per case in microseconds, three
  processes with one warmup per case. Input and output strings cross the Rust
  boundary in QuickJS. Luau was measured with two adapters: an intermediate
  `serde_json::Value` and a direct streaming conversion into Lua tables plus
  serialization of returned tables. Neither performs network requests,
  database I/O or credential access; timings cover the complete chosen
  adapter.
- Separate VM checks (not part of the timings) covered selected missing host
  functions, separate globals, interruption, and rejection of an 8 MiB buffer
  under a 4 MiB limit.

## Limitations

- Synthetic single-machine Windows microbenchmarks, not production
  measurements. One machine (Ryzen 5 5600X, Windows x64); other hardware and
  operating systems will differ.
- Small samples: 10 process pairs per setting (first pair dropped) and 30
  timed calls per JSON case; medians are reported, no variance analysis.
- Private committed memory differs from physical working set, and peak working
  set includes process startup and all rounds — the memory columns are not
  pure VM cost.
- The JSON comparison depends on the adapter: Luau's direct streaming adapter
  beats QuickJS, its `serde_json::Value` adapter loses.
- The binaries are standalone harnesses measuring VM plus adapter overhead,
  not the integrated node runtime.
- The VM checks do not certify sandbox security; no security audit was
  performed on either runtime.

## Source

Raw data committed next to this note: `samples.json` (per-setting rows for
both engines) and `json-samples.json` (per-call JSON timings). The harness
scripts (`measure.py`, `report.py`) and the Rust harness projects lived in a
temporary directory outside the repo and are not committed.
