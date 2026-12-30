#!/usr/bin/env node

// Hevy → Mundus Core: reads a Hevy export and writes `core.workout` objects through the
// Engine's localhost RPC. No database, no external account, no stored
// credential. Usage and the field mapping are in docs/hevy.md.

import { readFile } from "node:fs/promises";
import path from "node:path";
import process from "node:process";
import { validateWorkoutDraft } from "../connectors/hevy/canonical.mjs";
import { readCsvRecords } from "../connectors/hevy/csv.mjs";
import { formatReport, runImport } from "../connectors/hevy/import.mjs";
import { fetchHevySetRows } from "../connectors/hevy/live.mjs";
import {
  LOCK_FILE_NAME,
  createEngineClient,
  readEngineLock,
  resolveDataDir,
} from "../connectors/lib/engine-rpc.mjs";
import { assertNotLive } from "../connectors/lib/data-guard.mjs";
import { buildWorkoutDrafts, readSetRows } from "../connectors/hevy/workout.mjs";

const USAGE = `Usage: node scripts/hevy-import.mjs (--csv <file> | --live) [options]

Imports Hevy workouts into Mundus Core as core.workout objects through the running
Engine's localhost RPC. Re-running the same export writes nothing.

  --csv <file>       Hevy export CSV (one row per set)
  --live             fetch from the Hevy API instead; reads HEVY_API_KEY
  --dry-run          read-only: report what would happen, write nothing
  --no-update        never rewrite a workout that already exists
  --data-dir <dir>   Engine data dir (default: MUNDUS_DATA_DIR, else the OS one)
  --limit <n>        import only the first n workouts
  --json             machine-readable report on stdout
  -h, --help         this text

Exit codes: 0 nothing left to do, 1 some workout could not be imported,
2 the command line is wrong.`;

function fail(message) {
  const error = new Error(message);
  error.usage = true;
  throw error;
}

function parseArgs(argv) {
  const options = {
    csv: null,
    live: false,
    dryRun: false,
    allowUpdate: true,
    dataDir: null,
    limit: null,
    json: false,
    help: false,
  };
  const takeValue = (index, name) => {
    const value = argv[index + 1];
    if (value === undefined || value.startsWith("--")) fail(`${name} needs a value`);
    return value;
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    switch (arg) {
      case "--csv":
        options.csv = takeValue(index, "--csv");
        index += 1;
        break;
      case "--data-dir":
        options.dataDir = takeValue(index, "--data-dir");
        index += 1;
        break;
      case "--limit": {
        const raw = takeValue(index, "--limit");
        const limit = Number(raw);
        if (!Number.isInteger(limit) || limit <= 0)
          fail(`--limit must be a positive integer, got ${raw}`);
        options.limit = limit;
        index += 1;
        break;
      }
      case "--live":
        options.live = true;
        break;
      case "--dry-run":
        options.dryRun = true;
        break;
      case "--no-update":
        options.allowUpdate = false;
        break;
      case "--json":
        options.json = true;
        break;
      case "-h":
      case "--help":
        options.help = true;
        break;
      default:
        fail(`unknown argument ${arg}`);
    }
  }
  if (!options.help && options.csv === null && !options.live) fail("pass --csv <file> or --live");
  if (options.csv !== null && options.live) fail("pass either --csv or --live, not both");
  return options;
}

/// The API key comes from `HEVY_API_KEY`, or from the local store the app's
/// connector dialog writes (`<data-dir>/connectors/hevy.json`).
async function liveApiKey(options) {
  if (process.env.HEVY_API_KEY) return process.env.HEVY_API_KEY;
  try {
    const dataDir = assertNotLive(options.dataDir ?? resolveDataDir());
    const body = JSON.parse(await readFile(path.join(dataDir, "connectors", "hevy.json"), "utf8"));
    if (typeof body.key === "string" && body.key.trim() !== "") return body.key.trim();
  } catch {
    // no stored key — the live fetch fails with its own clear message
  }
  return "";
}

async function readSource(options) {
  if (options.csv !== null) {
    const text = await readFile(path.resolve(options.csv), "utf8");
    return readSetRows(readCsvRecords(text));
  }
  return fetchHevySetRows({ apiKey: await liveApiKey(options) });
}

function reportProblems(problems) {
  for (const problem of problems) console.error(`  ${problem}`);
}

async function main(argv) {
  let options;
  try {
    options = parseArgs(argv);
  } catch (error) {
    console.error(error.message);
    console.error(USAGE);
    return 2;
  }
  if (options.help) {
    console.log(USAGE);
    return 0;
  }
  try {
    return await run(options);
  } catch (error) {
    console.error(`import failed: ${error.message}`);
    return 1;
  }
}

async function run(options) {
  const source = await readSource(options);
  if (source.problems.length > 0) {
    console.error(`${source.problems.length} source row(s) cannot be imported:`);
    reportProblems(source.problems);
    return 1;
  }
  const built = buildWorkoutDrafts(source.rows);
  if (built.problems.length > 0) {
    console.error(`${built.problems.length} workout(s) cannot be imported:`);
    reportProblems(built.problems);
    return 1;
  }
  const validated = built.drafts.flatMap((draft) => validateWorkoutDraft(draft));
  if (validated.length > 0) {
    console.error(`refusing to write: ${validated.length} canonical problem(s)`);
    reportProblems(validated);
    return 1;
  }
  const drafts = options.limit === null ? built.drafts : built.drafts.slice(0, options.limit);
  if (drafts.length === 0) {
    console.error("the source holds no workout");
    return 1;
  }

  const dataDir = options.dataDir ?? resolveDataDir();
  const lock = await readEngineLock(path.join(dataDir, LOCK_FILE_NAME));
  const client = createEngineClient({ lock, clientClass: "hevy-import" });
  const result = await runImport({
    client,
    drafts,
    dryRun: options.dryRun,
    allowUpdate: options.allowUpdate,
  });

  if (options.json) {
    console.log(
      JSON.stringify(
        {
          type: result.type,
          dryRun: result.dryRun,
          counts: result.counts,
          failures: result.failures,
          items: result.items.map((item) => ({
            id: item.draft.objectId,
            title: item.draft.title,
            action: item.action,
            reason: item.reason,
          })),
        },
        null,
        2,
      ),
    );
  } else {
    console.log(formatReport(result));
  }
  const failed = result.counts.conflict > 0 || result.failures.length > 0;
  return failed ? 1 : 0;
}

process.exitCode = await main(process.argv.slice(2));
