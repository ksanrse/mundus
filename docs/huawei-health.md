# Huawei Health connector

Huawei Health is the second external source connected to Mundus Core: workout
summaries from the Huawei Health data export, turned into `core.workout`
objects and written through the running Engine. It never opens `ark.db`, never
keeps a credential, and never touches a Huawei account — there is no live
connection at all, only the export file.

```
Huawei Health export JSON ──▶ ExportRow ──▶ core.workout draft ──▶ Engine /v1/rpc
                                 (one shape per entry)              objects.upsert
```

## Provenance: clean-room, and why

The sibling integrations repo (github.com/makekosmos/integrations) is publicly
readable, and its `huawei-health` package was inspected for this connector. Two
facts decided the design:

- the repo carries **no license**, so no code may be ported from it;
- its package is a **live cloud-sync worker**: it signs in through Huawei OAuth
  and pulls pages from private cloud endpoints with a session secret.

The owner directive for this catalog forbids embedded secrets and invented live
authorization, and Huawei Health has no public API. So this connector is a
**clean-room implementation over the export file format**: no code was copied,
and the format facts it relies on (field names, sport-type codes, the file
shapes) are properties of Huawei's export, cross-checked against public
descriptions of that export rather than against any one parser. The connector
imports the file a user already has; it never authenticates anywhere.

## What it needs

- a running Engine (`Engine` owns the database and the only write path, see
  `docs/write-boundary.md`);
- Node, as for every other script in `scripts/`;
- the data dir, either `MUNDUS_DATA_DIR` or the platform default
  (`%APPDATA%\Mundus`, `~/Library/Application Support/Mundus`,
  `$XDG_CONFIG_HOME/Mundus`).

Discovery and authentication come from `<data-dir>/engine.lock.json`, exactly as
for the Hevy connector (docs/hevy.md): the listen port, the protocol version and
the bearer token. The token is read and sent, never printed, never stored.

## Usage

```bash
# what would happen, writing nothing
node connectors/huawei-health/cli.mjs --export ~/Downloads/motion-path-detail-data.json --dry-run

# import
node connectors/huawei-health/cli.mjs --export ~/Downloads/motion-path-detail-data.json

# several files (the current ZIP export holds one JSON per period)
node connectors/huawei-health/cli.mjs --export a.json --export b.json

# import, but never rewrite a workout that already exists
node connectors/huawei-health/cli.mjs --export a.json --no-update

# machine-readable report
node connectors/huawei-health/cli.mjs --export a.json --json
```

| Flag            | Meaning                                                          |
| --------------- | ---------------------------------------------------------------- |
| `--export <file>` | export JSON ("motion path detail data"); repeatable            |
| `--dry-run`     | plan only: reads the Engine, writes nothing                      |
| `--no-update`   | a workout that already exists is left as it is                   |
| `--data-dir`    | override the Engine data dir                                     |
| `--limit <n>`   | import the first n workouts                                      |
| `--json`        | JSON report on stdout                                            |

Exit codes: `0` nothing left to do, `1` a workout could not be imported, `2` the
command line is wrong. A dry run needs the Engine too, because telling a create
from a skip means reading what is already stored.

The CLI lives in the connector directory, not in `scripts/`: the catalog keeps
each connector self-contained, and `scripts/hevy-import.mjs` stays the Hevy
wrapper it already is.

## The export

Huawei Health delivers a ZIP on a data-export request (in the app's privacy
export). The connector reads **one extracted JSON file** — the "motion path
detail data" — not the ZIP itself, and not an encrypted ZIP; extracting is the
user's step. The file has shipped in three shapes, all accepted:

- **day-grouped** — a list of `{ recordDay, motionPathData: [...] }`;
- **flat** — a list of activity entries directly;
- **current** — entries whose summary travels as a JSON-encoded string in
  `summaryData` (older files carry the same summary inside the `attribute`
  string, after the `HW_EXT_TRACK_SIMPLIFY@is` marker).

Two quirks of real files are handled in `connectors/huawei-health/export.mjs`:
a BOM, and a `partTimeMap` object whose keys the exporter sometimes writes
without quotes, which makes the whole file invalid JSON. The repair replaces
that one value with `null` (brace-matched, string-aware); a file that still does
not parse after the repair is refused with its own error.

Only the **summary level** is read. The per-second track data (route points,
heart-rate points) stays untouched inside `content.huaweiHealth.raw` — preserved,
not modeled.

| Export field   | Meaning                                        |
| -------------- | ---------------------------------------------- |
| `sportType`    | integer sport code (table below)               |
| `startTime`    | epoch milliseconds, UTC                        |
| `totalTime`    | duration, milliseconds                         |
| `totalDistance` | metres (summary)                              |
| `totalCalories` | milli-kcal (summary; divided by 1000)         |
| `timeZone`     | offset string such as `+0300`, kept as written |

A row whose `sportType`, `startTime` or `totalTime` cannot be read stops with a
problem: a duration guessed from a broken field would be invented data. A
`startTime` that lands outside 2000–2100 is refused too — that is what a
seconds-vs-milliseconds confusion looks like, and it must not become a 1970
workout.

## Mapping

`props` must match the registered type exactly, so it carries only what
`core/crates/domain/src/type/definitions/workout.json` declares. Everything
else the export said goes into `contentJson`, whose contract for this type is a
free-form JSON object — nothing is dropped.

| Export         | `props`                                   | `content.huaweiHealth`              |
| -------------- | ----------------------------------------- | ----------------------------------- |
| `sportType`    | `activity` (token, table below)           | `sport.code`, `sport.name`          |
| `startTime`    | `startedAt` (UTC ISO)                     | `workout.startTimeMs`, `startedAt`  |
| `totalTime`    | `durationSec` (rounded seconds)           | `workout.durationMs`                |
| `totalDistance` | `distanceM` (metres)                     | `workout.totalDistance`             |
| `totalCalories` | `calories` (integer kcal)                | `workout.totalCalories`             |
| `timeZone`     | —                                         | `workout.timeZone`                  |
| whole entry    | —                                         | `raw`, `summary`, `recordDay`       |

`avgHeartRate` is `null` and `exercises` is empty: the summary level carries no
average heart rate and no strength sets, and the schema allows both. Inventing
sets would be worse than an empty list. The title is derived —
`<Sport name> <date>`, for example `Run 2024-03-15` — because the export
summary carries no title field.

Sport codes read so far (unknown codes import as `other`, with the raw code
kept in `content.huaweiHealth.sport`):

| Code | Sport             | `activity`     |
| ---- | ----------------- | -------------- |
| 2    | Mountain hike     | `hike`         |
| 3    | Cycle             | `cycle`        |
| 4    | Run               | `run`          |
| 5    | Walk              | `walk`         |
| 101  | Indoor run        | `run`          |
| 102  | Pool swim         | `swim`         |
| 103  | Indoor cycle      | `cycle`        |
| 104  | Open water swim   | `swim`         |
| 111  | Cross trainer     | `cross-trainer`|
| 117  | Other             | `other`        |
| 118  | Cross-country run | `run`          |
| 145  | Crossfit          | `crossfit`     |
| 262  | Pool swim         | `swim`         |
| 282  | Hike              | `hike`         |

## Idempotency and what it will not do

The object id is `huawei-health-workout-<sha256(startTimeMs, sportType)[0..32]>`,
so a re-run targets the same objects:

- nothing changed → no write at all (`skip`);
- the export changed → one `objects.upsert` with the new props (`update`);
- the object was never there → one `objects.upsert` (`create`).

Every write carries `expectedSnapshot` read immediately before it, so a
concurrent edit fails as a conflict instead of being overwritten. The connector
only writes objects whose `source` is `huawei-health` and whose `sourceId`
matches; an id already owned by anything else is reported as a conflict and left
alone. A title changed in the app is kept on the next update. Two entries in one
export claiming the same identity (same start and sport) are refused rather than
merged. The convergence engine itself is shared with future connectors in
`connectors/lib/converge.mjs`.

What the connector deliberately does not do:

- **no live «api» connection.** Huawei Health has no public API; the private
  cloud endpoints other projects sync against are not something this repo
  authenticates against. The registry entry therefore declares a single
  file-import connection, and the build lint refuses an `api` connection that
  does not name a `keyFile`/`keyEnv`.
- **no ZIP handling.** The user extracts the JSON; encrypted ZIPs are out of
  scope.
- **no track-point modeling.** Route and heart-rate points stay raw in the
  content; `avgHeartRate` stays `null` rather than guessed.

## Tests

```bash
node --test connectors/huawei-health/workout.test.mjs connectors/huawei-health/import.test.mjs
```

Synthetic fixtures and a recording stub for the RPC. `workout.test.mjs` covers
the pure layer — the three export shapes, the partTimeMap repair, unreadable
entries, units, identity and the schema contract against
`core/crates/domain/src/type/definitions/workout.json`; `import.test.mjs` covers
the create/skip/update/conflict decisions and the request shape. The suite is
not wired into `just test-static` yet — the justfile is owned by another worker
— exactly as docs/hevy.md notes for the Hevy suite.

## Build and integrity

`node scripts/build-connectors.mjs` builds the whole catalog (see
connectors/README.md): manifest lint, `node --check`, the connector's tests,
then the payload under `connectors/dist/` with per-file sha256 and a digest in
`integrity.json`, plus the catalog artifact at the dist root. The dist tree is
gitignored — sources are committed, dist is generated.

## Real integration check

Against a built Engine in a throwaway data dir, so no user data is involved —
the same pattern as docs/hevy.md:

```bash
mkdir -p .tmp/huawei-e2e/data
MUNDUS_DATA_DIR="$PWD/.tmp/huawei-e2e/data" MUNDUS_SKIP_SYNC=1 ./target/debug/mundus-engine.exe &

export MUNDUS_DATA_DIR="$PWD/.tmp/huawei-e2e/data"
node connectors/huawei-health/cli.mjs --export .tmp/huawei-e2e/run.json --dry-run   # create N
node connectors/huawei-health/cli.mjs --export .tmp/huawei-e2e/run.json             # create N
node connectors/huawei-health/cli.mjs --export .tmp/huawei-e2e/run.json             # skip N
```

Then read one object back with `objects.list` for `core.workout` and
`objects.get`: `propsJson` matches the schema, and `contentJson.huaweiHealth`
holds the raw entry, the summary and the original units.
