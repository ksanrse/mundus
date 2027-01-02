# Health data model

Mundus stores health data in three vendor-neutral layers inside `ark.db`. New connectors (Apple Health, Garmin, Oura, Whoop, Withings) write into these layers without changing Core schemas or tables.

## Storage layers

- `objects` stores discrete sessions and atomic multi-channel records.
  - `core.workout` (`0.2.0`) stores completed workouts (`activity`, `startedAt`, `durationSec`, `distanceM`, `avgHeartRate`, `calories`, `exercises`, `source`, `sourceId`, `deviceId`).
  - `core.sleep` (`0.1.0`) stores sleep sessions (`startedAt`, `endedAt`, `durationSec`, `deepSec`, `lightSec`, `remSec`, `awakeSec`, `isNap`, `source`, `sourceId`, `deviceId`). Normalized stage spans live in `contentJson.stages` with values `deep`, `light`, `rem`, `awake`, and `unknown` for intra-session gaps.
  - `core.body-measurement` (`0.1.0`) stores weigh-ins and body composition (`measuredAt`, `weightKg`, `heightCm`, `heartRateBpm`, `method`, optional composition estimates, `source`, `sourceId`, `deviceId`). Raw bioimpedance channels live in `contentJson.impedance` as `{ path, freqKhz, ohm }`, so switching scales (0, 6, or 12 channels) requires no schema change.
  - `core.blood-pressure` (`0.1.0`) stores cuff readings (`measuredAt`, `systolicMmHg`, `diastolicMmHg`, `pulseBpm`, `source`, `sourceId`, `deviceId`).
- `metric_days` stores high-frequency scalar series partitioned by `(source, device_id, metric, day_utc)`. Each row keeps `[offset_sec, duration_sec, value]` triples plus `sample_count`, `min_val`, `max_val`, and `sum_val` rollups.
- `source_devices` stores metadata per `(source, device_id)` (`display_name`, `vendor_model`, `device_kind`, `priority`, `first_seen_at`, `last_seen_at`, `updated_at`). `metrics.append` auto-registers seen devices with `device_kind = "unknown"` and `priority = 100`. Lower `priority` wins during query deduplication.

Two partial expression indexes on `objects` keep event-time and source queries fast for `deleted_at IS NULL` without adding columns to `objects`.

- `idx_objects_event_time` indexes `(type_id, event_time DESC)` where `event_time` uses `COALESCE(json_extract(props_json, '$.startedAt'), json_extract(props_json, '$.measuredAt'), created_at)` guarded by `json_valid(props_json)`.
- `idx_objects_source_device` indexes `(type_id, source, deviceId)` guarded by `json_valid(props_json)`.

Full-text indexing (`object_search_fts`) skips `contentJson` for `core.sleep`, `core.body-measurement`, `core.blood-pressure`, and `core.workout` while still indexing `title` and `propsJson`.

## Dry facts and vendor boundaries

- Store direct sensor measurements and skip vendor-derived estimates that apps can recompute (for example calories, step-based distance, and proprietary body-fat formulas when raw impedance is available).
- Keep sleep stages and stress scores only when the vendor API does not expose raw accelerometer or R-R interval streams.
- Vendor-specific naming stays inside the connector package and its private `sync_kv` checkpoints. Never write vendor stream labels such as `legacy-9` or `point-10006` into `objects`, `metric_days`, or `source_devices`.

## Canonical catalog

Call `metrics.catalog` to discover the built-in contract defined in `core/crates/domain/src/metrics.rs` and `core/crates/domain/src/health.rs`.

- `metrics` lists every built-in metric name, canonical unit, aggregation kind (`cumulative` or `gauge`), and valid bounds.
  - Cumulative metrics: `steps` (`count`), `floors` (`count`), `altitude_gain_m` (`m`), `active_time_sec` (`sec`), `in_bed` (`sec`).
  - Gauge metrics: `heart_rate` (`bpm`), `resting_heart_rate` (`bpm`), `hrv_rmssd_ms` (`ms`), `hrv_sdnn_ms` (`ms`), `spo2` (`pct`), `respiratory_rate` (`brpm`), `skin_temp_c` (`c`), `body_temp_c` (`c`), `wrist_temp_delta_c` (`c`), `altitude_m` (`m`), `stress_score` (`score`), `vo2_max` (`ml_kg_min`), `blood_glucose_mmol` (`mmol_l`).
- Custom metrics must use namespaced `vendor.metric` format (`[a-z][a-z0-9_]*` per segment, max 64 chars) with a lowercase unit (`<= 32` chars). `metric_days` rejects conflicting units inside a batch, across batches, and on reads.
- `workoutActivities` lists the canonical `core.workout` `props.activity` tokens enforced at connector write time (`run`, `walk`, `hike`, `cycle`, `swim`, `strength`, `cross-trainer`, `crossfit`, `hiit`, `rowing`, `yoga`, `pilates`, `dance`, `ski`, `snowboard`, `skate`, `climb`, `boxing`, `martial-arts`, `tennis`, `badminton`, `basketball`, `football`, `volleyball`, `golf`, `triathlon`, `stretching`, `meditation`, `other`).
- `deviceKinds` lists the allowed `source_devices.device_kind` values (`watch`, `band`, `ring`, `phone`, `scale`, `bp_monitor`, `chest_strap`, `cgm`, `app`, `unknown`).

## Query patterns for Atlas

All operations are served on Engine `/v1/rpc` with top-level JSON parameters.

- `metrics.catalog` returns `{ metrics, workoutActivities, deviceKinds }`.
- `metrics.series` accepts optional `source` and `deviceId` and returns stored `(metric, unit, source, deviceId, firstDayUtc, lastDayUtc, totalSamples, dayCount)` tuples.
- `metrics.query` accepts `metric`, `fromMs`, `toMs`, optional `source`, `deviceId`, `bucket` (`raw`, `hour`, `day`), `tzOffsetMin` (`-840..=840`), and `dedupe` (`none` or `priority`). Responses include `aggregation` and `dedupe`. With `dedupe: "priority"`, overlapping devices in the same UTC minute resolve to the device with the lowest `(priority, source, deviceId)`.
- `metrics.devices.list` accepts optional `source` and returns devices ordered by `priority ASC, source ASC, deviceId ASC`.
- `metrics.devices.upsert` patches `displayName`, `vendorModel`, `deviceKind`, and `priority`. Connector calls force `preserveUserFields: true` so auto-discovery fills blanks without overwriting user labels, non-`unknown` device kinds, or custom priority.
- `objects.list` accepts `typeId`, `ids`, `query`, `summaries`, `limit` (`1..=1000`), `offset`, `from`, `to`, `source`, `deviceId`, `activity`, `sortBy` (`updatedAt`, `occurredAt`, `occurredAtAsc`), and `includeDeleted`. Setting `from` or `to` defaults sorting to `occurredAt`.

Example Atlas query for runs from one period:

```json
{
  "operation": "objects.list",
  "typeId": "core.workout",
  "activity": "run",
  "from": "2026-01-01T00:00:00.000Z",
  "to": "2026-12-31T23:59:59.999Z",
  "sortBy": "occurredAt",
  "summaries": true,
  "limit": 50
}
```

Example Atlas query for deduplicated local daily steps in UTC+3:

```json
{
  "operation": "metrics.query",
  "metric": "steps",
  "fromMs": 1798146000000,
  "toMs": 1798232400000,
  "bucket": "day",
  "tzOffsetMin": 180,
  "dedupe": "priority"
}
```

## Heavy binary data

Store raw GPS tracks (GPX, TCX, FIT) and high-rate waveforms (250 to 512 Hz ECG) in `content_files` instead of `contentJson`. Reference them by sha256 digest from the owning object so `objects`, FTS, and sync payloads stay compact.

## Checklist for adding a new connector

1. Map vendor metrics to `CANONICAL_METRICS` units (for example convert Apple Health SpO2 fractions `0..1` to `pct` `0..100`) or use `vendor.metric` namespacing.
2. Map vendor workout types to `CANONICAL_WORKOUT_ACTIVITIES` and default unknown codes to `"other"` while preserving raw vendor codes in `contentJson`.
3. Derive deterministic object IDs from stable event identity (for example SHA-256 prefix of timestamp and sport code) and populate `source`, `sourceId`, and `deviceId`.
4. Call `metrics.devices.upsert` with `deviceKind` and `vendorModel` when available (`preserveUserFields: true` is enforced by the host).
5. Preserve existing `title` and `createdAt` on updates, skip unchanged objects, and handle vendor deletions only for rows matching the connector's own `source`.
6. Stitch multi-page sessions (such as sleep) across HTTP page boundaries and mark missing intra-session intervals as `"unknown"`.
7. Keep vendor checkpoints private in `sync_kv` under `mundus.connector.<id>.*` and never embed vendor-computed estimates in canonical fields.
8. Add connector tests and run `node scripts/build-connectors.mjs`.
