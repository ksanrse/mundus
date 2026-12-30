# `usage.timeline` — one UTC day of compact usage spans

`usage.timeline` is a read-only Mundus Core operation. It returns the spans already
stored in the compact `usage_days` rows for one UTC day, in chronological
order, paged. It reads existing data only: no migration, no new table, no
write.

The response is built for a timeline view: one item per compact span, with
the tracked app id (never an executable path), the offset from UTC midnight,
the duration, and the idle/private flags.

## Request

```json
{
  "operation": "usage.timeline",
  "day": "2026-05-04",
  "device_id": "device-laptop",
  "offset": 0,
  "limit": 200,
  "include_titles": false
}
```

| Parameter        | Required | Type    | Default     | Meaning                                                                                              |
| ---------------- | -------- | ------- | ----------- | ---------------------------------------------------------------------------------------------------- |
| `day`            | yes      | string  | —           | Exact UTC date, `YYYY-MM-DD`. `2026-5-4`, `2026-05-04T00:00:00Z`, or an impossible date is rejected. |
| `device_id`      | no       | string  | all devices | Only the row this device reported for the day.                                                       |
| `offset`         | no       | integer | `0`         | Index into the ordered page stream. Negative is rejected.                                            |
| `limit`          | no       | integer | `200`       | Page size, `1..=1000`. Values outside that range are rejected rather than clamped.                   |
| `include_titles` | no       | boolean | `false`     | Adds `title` to items. Private spans never carry a title.                                            |

Unknown parameter names are rejected, so a misspelled key fails instead of
silently reading the default.

## Response

```json
{
  "day": "2026-05-04",
  "items": [
    {
      "deviceId": "device-laptop",
      "appId": "app-vscode",
      "startSecond": 32100,
      "durationSeconds": 900,
      "idle": false,
      "private": false
    },
    {
      "deviceId": "device-laptop",
      "appId": "app-browser",
      "startSecond": 33000,
      "durationSeconds": 300,
      "idle": true,
      "private": true
    }
  ],
  "nextOffset": 2
}
```

- `day` echoes the requested date.
- `items` is chronological across devices: `startSecond` ascending, ties broken
  by `deviceId` then `appId`, so paging is stable for an unchanged day.
- `startSecond` counts from `00:00:00Z` of `day`, `0..86399`.
- `durationSeconds` is the span length in seconds; a span that crosses
  midnight is stored and returned as two items, one per day.
- `idle` is the compact flag bit 0, `private` is bit 1. Unused bits are
  ignored.
- `title` is present only when `include_titles` is true, the span is not
  private, and the stored title dictionary has a non-blank entry at that index.
  A private span never returns a title.
- `nextOffset` is the offset to request for the next page, or `null` when this
  page ends the day. Passing an offset past the end returns an empty `items`
  array and `null`.

`appId` is the tracked app id. The operation never returns a process path,
command line, or any other executable detail.

## Pagination is a snapshot, not a cursor

`offset` indexes the day **as it is at read time**. `usage_days` is mutable:
the tracker keeps merging new spans into the same day row, and sync can land
another device's row for that day at any moment. A write between two pages can
therefore shift an item across the page boundary, so a caller that pages while
usage is being recorded should expect possible duplicates or gaps and must not
treat `offset` as a durable cursor. Re-reading from `0` is always safe.

## Examples

Through the Engine's Mundus Core host (`MundusCoreHost::request` wraps the same JSON):

```json
{ "operation": "usage.timeline", "day": "2026-05-04" }
```

One page of the day, with titles, for one device:

```json
{
  "operation": "usage.timeline",
  "day": "2026-05-04",
  "device_id": "device-laptop",
  "offset": 200,
  "limit": 100,
  "include_titles": true
}
```

Continue until `nextOffset` is `null`:

```json
{ "operation": "usage.timeline", "day": "2026-05-04", "offset": 300, "limit": 100 }
```

## Failure behavior

The operation returns an error envelope (`ok: false`) and no partial page for:

- a `day` that is not an exact `YYYY-MM-DD` UTC date;
- `offset < 0`;
- `limit` outside `1..=1000`;
- an unknown parameter name;
- a missing `day`.

Malformed stored spans do not fail the read. A span with the wrong arity,
non-numeric fields, a non-positive duration, a start outside the day, a span
that would run past midnight, or an app index with no dictionary entry is
skipped. Dictionaries (`a`, `t`) are resolved inside the payload of each
device's own day row, so the same index across devices never mixes apps or
titles.

## App names for a selected period

Collect distinct `appId` values from the page stream and send batches of up to
1,000 IDs. The lookup works independently of the all-time ranking.

```json
{ "operation": "usage.apps.labels", "app_ids": ["editor-old", "editor"] }
```

```json
{
  "editor-old": { "canonicalId": "editor", "displayName": "Editor" },
  "editor": { "canonicalId": "editor", "displayName": "Editor" }
}
```

Group the current report by `canonicalId`. Version-specific installs can
share the most recently seen ID. Keep the original IDs in history because the
representative may change on update. Missing IDs are omitted. Retain their
time under their original IDs. Never use a document title as a fallback.

## An exact interval for `usage.analytics`

`usage.analytics` reads one window of recorded usage. A request names that
window either as the trailing day count `range_days` or as the exact interval
`from_ms` with `to_ms`, never as both.

```json
{ "operation": "usage.analytics", "from_ms": 1777852800000, "to_ms": 1777886400000 }
```

| Parameter               | Required | Type    | Default | Meaning                                                                    |
| ----------------------- | -------- | ------- | ------- | -------------------------------------------------------------------------- |
| `range_days`            | no       | integer | `21`    | Trailing UTC days ending today, both ends included. At most `3650`.        |
| `from_ms`               | pair     | integer | —       | Start of the interval in Unix milliseconds, included. At or after `0`.     |
| `to_ms`                 | pair     | integer | —       | End of the interval in Unix milliseconds, excluded. Above `from_ms`.       |
| `top_apps_limit`        | no       | integer | `8`     | Ranked applications returned.                                             |
| `recent_sessions_limit` | no       | integer | `24`    | Recent sessions returned.                                                 |

`from_ms` and `to_ms` are read together: one without the other is rejected.
`to_ms` is exclusive, so a span starting exactly at `from_ms` counts and one
starting exactly at `to_ms` does not. Both forms cover at most 3,650 days, the
widest history Atlas asks for; a wider window is rejected rather than cut down,
because a silent truncation would look like missing activity. A `range_days`
at or below `0` still reads as the default `21`, as it did before the interval
existed.

The response is the same snapshot either way, and its numbers are clipped to
the window: time that falls inside it counts, time that falls outside it does
not. `dailyTrend` covers the UTC days the window touches, so a window across
midnight reports both days.

A request that names no window keeps the old answer: the trailing `range_days`
days, `21` by default. Old callers need no change, and the pre-dotted alias
accepts the interval too.

The operation returns an error envelope (`ok: false`) and no partial snapshot
for:

- `range_days` above `3650`;
- `range_days` sent together with `from_ms` or `to_ms`;
- `from_ms` without `to_ms`, or `to_ms` without `from_ms`;
- `from_ms` below `0`, or `from_ms` not below `to_ms`;
- any included instant after 9999-12-31 UTC;
- an interval wider than 3,650 days.

## Reading history across an upgrade

New foreground time comes from compact intervals. Analytics also includes
legacy sessions on days without compact records for that device. On the first
compact day, a closed session with a positive duration is retained if it ends
at or before the first compact interval. Overlapping legacy sessions are
excluded as a whole because their totals do not identify which seconds were
active. A malformed first day cannot establish a trusted cutoff.

The hourly chart splits active time at UTC hour boundaries. Legacy session
totals are distributed proportionally to elapsed time. The interval list in
Manager shows only compact history, so a period containing legacy-only time
can have a larger analytics total than the interval list.

## What counts as activity on Windows

Foreground changes wake the tracker. A fallback poll runs every five seconds
by default. Intervals have whole-second resolution, so a switch and return
within one second may leave no separate entry. Time while the session is
locked or the computer is asleep is excluded.

After three minutes without input by default, the tracker marks the foreground
interval idle. Audible playback from the foreground executable on the default
output device can keep the interval active. This uses the audio session's
level meter, without recording audio. Silent video can count as idle, and
audio from a different tab of the same browser can count as activity. These
are estimates of app use, not a measure of attention.

## What counts as activity on macOS

macOS has no event pump: the tracker observes every five seconds, and every
thirty seconds while the screen is locked, the display sleeps or another user
has the console. A switch shorter than the poll can go unrecorded, and a
boundary is off by up to one poll.

The foreground app is the owner of the frontmost ordinary window. An active app
with no window leaves the time with the window below it. Window titles and
private browsing are not read, so the tracker asks for no privacy permission.
There are no app icons and no playback signal: a video watched without input
turns idle after three minutes.

One observation is a window list, a session and idle read and one process path
lookup. A five-minute run of an Engine with the tracker used about 0.1 s more
CPU time than one without it (Apple silicon, release build).

## Recovery after a restart

The tracker periodically checkpoints its open interval and queued writes to
`usage-timeline/tail-<device digest>.log` under the Engine data directory.
The file contains app IDs, second boundaries and idle/private flags. Recovered
intervals have no window title. The first observation after restart starts a
new interval, leaving the time the process was down unaccounted for.

An untitled fragment fills only gaps in that device's existing intervals.
If the store committed a heartbeat just before the crash, replay preserves
its title, duration and flags. Replaying a second time adds no extra seconds.

An open interval is checkpointed about every ten seconds while the tracker
receives samples. A crash can lose time since the last checkpoint. During a
storage outage, the queue keeps up to 64 fragments after coalescing adjacent
ones. Overflow drops the oldest fragment and logs the loss. Recovery ignores
future entries, entries ending more than seven days ago and individual
intervals longer than six hours.

## Related operations

`usage.analytics` still answers to its pre-dotted name `get_usage_analytics`,
which the current Atlas client sends. That alias is a compatibility shim, not
a second operation: new callers use `usage.analytics`, and both names accept
the same parameters.
