# Activity sync journal

Engine runs maintenance once per 24 hours by default. It removes older references to superseded versions from the sync journal. The seven-day window applies only to those references. Recorded activity remains available beyond seven days.

## Retention rule

The store removes a reference only if a newer HLC exists for the same entity type and ID, the reference is older than seven days, and its sequence number falls within the confirmed range for that origin. The latest version, including a deletion marker, remains available. The operation leaves activity records, sync versions and cursors unchanged.

Maintenance uses the contiguous cursor for other devices. For local writes it can also use the journal head, since the local device allocates consecutive sequence numbers. Each transaction removes at most 2,000 references. The Engine pauses between batches and stops after 500 batches per pass.

## Measurement

On 2026-12-12 we compared retention windows on one copy of a development database. The figures include the journal table and its entity index in isolation after VACUUM, with 4 KiB pages. The live file size depends on page reuse and SQLite settings.

| horizon            | refs       | isolated bytes |
| ------------------ | ---------- | -------------- |
| Before maintenance | 118,252    | 35.9 MB        |
| 30 d               | 112,898    | 34.2 MB        |
| 14 d               | 57,396     | 16.8 MB        |
| 10 d               | 50,230     | 14.5 MB        |
| **7 d (default)**  | **49,828** | **14.4 MB**    |
| 5 d                | 45,672     | 13.1 MB        |
| 3 d                | 34,767     | 9.7 MB         |
| 1 d                | 27,927     | 7.5 MB         |

Compared with a fresh 30-day pass, the seven-day pass saved about 58% of journal space on this sample. Actual savings depend on update frequency. The 20,148 latest references alone would occupy roughly 6 MB. Cutting the window further reduces the time an older client can stay offline without encountering gaps.

## Offline devices

On the last page of a pull, current peers exchange the contiguous sequence boundary per origin via `usage_complete_through`. This lets them skip gaps left by compaction. The wire claim uses the cursor alone. Older peers may download surviving records again on subsequent syncs because their cursor stops at a gap. Both paths converge to the latest state. The offline peer test in `core/crates/sync/tests/usage_cursor_protocol.rs` exercises this after weeks offline.
