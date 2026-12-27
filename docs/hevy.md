# Hevy connector

Hevy is the first external source connected to Mundus Core: a workout log that exports
one row per set. The connector turns that export into `core.workout` objects
and writes them through the running Engine. It never opens `ark.db`, never
keeps a credential, and never touches a Hevy account unless asked.

```
Hevy export CSV ──▶ SetRow ──▶ core.workout draft ──▶ Engine /v1/rpc
    or Hevy API        (one shape for both sources)      objects.upsert
```

## What it needs

- a running Engine (`Engine` owns the database and the only write path, see
  `docs/write-boundary.md`);
- Node, as for every other script in `scripts/`;
- the data dir, either `MUNDUS_DATA_DIR` or the platform default
  (`%APPDATA%\Mundus`, `~/Library/Application Support/Mundus`,
  `$XDG_CONFIG_HOME/Mundus`).

Discovery and authentication come from `<data-dir>/engine.lock.json`: the
listen port, the protocol version and the bearer token. The token is read and
sent, never printed, never stored. Requests carry this process's own PID, which
the Engine re-checks against the calling user.

## Usage

```bash
# what would happen, writing nothing
just hevy-import --csv ~/Downloads/hevy.csv --dry-run

# import
just hevy-import --csv ~/Downloads/hevy.csv

# import, but never rewrite a workout that already exists
just hevy-import --csv ~/Downloads/hevy.csv --no-update

# machine-readable report
just hevy-import --csv ~/Downloads/hevy.csv --json
```

| Flag            | Meaning                                                          |
| --------------- | ---------------------------------------------------------------- |
| `--csv <file>`  | Hevy export, one row per set                                     |
| `--live`        | read the Hevy API instead; needs `HEVY_API_KEY` in the env        |
| `--dry-run`     | plan only: reads the Engine, writes nothing                      |
| `--no-update`   | a workout that already exists is left as it is                   |
| `--data-dir`    | override the Engine data dir                                     |
| `--limit <n>`   | import the first n workouts                                      |
| `--json`        | JSON report on stdout                                            |

Exit codes: `0` nothing left to do, `1` a workout could not be imported, `2` the
command line is wrong. A dry run needs the Engine too, because telling a create
from a skip means reading what is already stored.

## The export

The export is flat: a header row, then one row per set. Cells may be quoted and
then hold commas, doubled quotes and newlines — exercise notes usually do.

```
title,start_time,end_time,description,exercise_title,superset_id,exercise_notes,set_index,set_type,weight_kg,reps,distance_km,duration_seconds,rpe
```

Required columns: `title`, `start_time`, `end_time`, `exercise_title`,
`set_index`. One weight column (`weight_kg` or `weight_lbs`) and one distance
column (`distance_km` or `distance_miles`) are read when present; a file holding
both forms of the same measure is refused rather than guessed. A row whose
numbers, `set_index` or timestamps cannot be read stops the import: a duration
guessed from a broken `end_time` would be invented data.

## Mapping

`props` must match the registered type exactly, so it carries only what
`core/crates/domain/src/type/definitions/workout.json` declares. Everything
else the export said goes into `contentJson`, whose contract for this type is a
free-form JSON object — nothing is dropped.

| Hevy             | `props`                                   | `content.hevy`                              |
| ---------------- | ----------------------------------------- | ------------------------------------------- |
| `title`          | object title (fallback `Hevy <date>`)      | `workout.title`                             |
| `start_time`     | `startedAt` (UTC ISO)                      | `workout.startTime`, `workout.startedAt`    |
| `end_time`       | `durationSec` = end − start                | `workout.endTime`, `workout.endedAt`        |
| `description`    | —                                          | `workout.description`                       |
| `exercise_title` | `exercises[].name`                         | `exercises[].title`                         |
| `exercise_notes` | —                                          | `exercises[].notes`                         |
| `superset_id`    | —                                          | `exercises[].supersetId`                    |
| `set_index`      | set order                                  | `exercises[].sets[].index`                  |
| `set_type`       | —                                          | `exercises[].sets[].type`                   |
| `weight_kg/lbs`  | `sets[].weightKg` (converted to kg)        | `sets[].weight` (original unit), `weightKg` |
| `reps`           | `sets[].reps`                              | `sets[].reps`                               |
| `distance_km/mi` | `distanceM` (summed, metres)               | `sets[].distance`, `sets[].distanceM`       |
| `duration_seconds` | —                                        | `sets[].durationSec`                        |
| `rpe`            | —                                          | `sets[].rpe`                                |

`activity` is always `strength`: Hevy logs strength training, and the raw
exercise titles stay in the content for anything else. `avgHeartRate` and
`calories` are `null` because the export does not report them.

Timestamps written without an offset (the CSV export does this) are read as
UTC, and the original string is kept in `content.hevy.workout.startTime` so the
assumption stays visible. A value that parses but is no real calendar day
(`2024-02-31`) is rejected, not shifted.

Rows are grouped into one workout per `(title, start_time)` pair.
`start_time` is part of the identity because it does not change when sets do.

## Idempotency and what it will not do

The object id is `hevy-workout-<sha256(title, start_time)[0..32]>`, so a re-run
targets the same objects:

- nothing changed → no write at all (`skip`);
- the export changed → one `objects.upsert` with the new props (`update`);
- the object was never there → one `objects.upsert` (`create`).

Every write carries `expectedSnapshot` read immediately before it, so a
concurrent edit fails as `object_conflict:stale_snapshot` and is reported as a
conflict instead of being overwritten. The connector only writes objects whose
`source` is `hevy` and whose `sourceId` matches; an id already owned by
anything else is reported as a conflict and left alone. A title changed in the
app is kept on the next update — the import adds data, it does not rename.

## Live API

`--live` reads `https://api.hevyapp.com/v1/workouts` page by page with
`HEVY_API_KEY` and maps the same fields, keeping each raw set object under
`content.hevy.exercises[].sets[].raw`. Only an explicit run reaches the network:
no schedule, no cache, no background collection. A missing key fails before any
request is made.

The live mapping is written against the documented field names and is not yet
verified against a real account — no key was available while writing it. The
CSV path is the tested one.

## Tests

```bash
just test-hevy
```

Synthetic fixtures and a recording stub for the RPC. `connectors/hevy/workout.test.mjs`
covers the pure layer — quoted multi-line cells, date forms, units, grouping and
the schema contract against `core/crates/domain/src/type/definitions/workout.json`;
`scripts/hevy-import.test.mjs` covers the create/skip/update/conflict decisions,
the request shape and the live adapter. The justfile recipe is not wired yet, so
the suite does not run in `just test-static`.

## Real integration check

Against a built Engine in a throwaway data dir, so no user data is involved:

```bash
mkdir -p .tmp/hevy-e2e/data
MUNDUS_DATA_DIR="$PWD/.tmp/hevy-e2e/data" MUNDUS_SKIP_SYNC=1 ./target/debug/mundus-engine.exe &

export MUNDUS_DATA_DIR="$PWD/.tmp/hevy-e2e/data"
just hevy-import --csv .tmp/hevy-e2e/push.csv --dry-run   # create 2
just hevy-import --csv .tmp/hevy-e2e/push.csv             # create 2
just hevy-import --csv .tmp/hevy-e2e/push.csv             # skip 2
```

Then read one object back with `objects.list` for `core.workout` and
`objects.get`: `typeVersion` is the live `0.1.0`, `propsJson` matches the
schema, and `contentJson.hevy` holds the original units and per-set detail.
