# `usage.timeline` — one UTC day of compact usage spans

`usage.timeline` is a read-only ARK operation. It returns the spans already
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

Through the Engine's ARK host (`ArkHost::request` wraps the same JSON):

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

## Related operations

`usage.analytics` still answers to its pre-dotted name `get_usage_analytics`,
which the current Atlas client sends. That alias is a compatibility shim, not
a second operation: new callers use `usage.analytics`.
