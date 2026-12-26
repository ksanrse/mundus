#!/usr/bin/env node

// Huawei Health → Mundus Core: reads the "motion path detail data" JSON of a
// Huawei Health data export and writes `core.workout` objects through the
// running Engine's localhost RPC. No database, no external account, no stored
// credential, no network: the export file is the only source. Usage and the
// field mapping are in docs/huawei-health.md.

import { readFile } from "node:fs/promises";
import path from "node:path";
import process from "node:process";
import { validateWorkoutDraft } from "./canonical.mjs";
import { readExport } from "./export.mjs";
import { formatReport, runImport } from "./import.mjs";
import { buildWorkoutDrafts } from "./workout.mjs";
import {
  LOCK_FILE_NAME,
  createEngineClient,
  readEngineLock,
  resolveDataDir,
} from "../lib/engine-rpc.mjs";

const USAGE = `Usage: node connectors/huawei-health/cli.mjs --export <file> [--export <file>...] [options]

Imports Huawei Health activities into Mundus Core as core.workout objects through
the running Engine's localhost RPC. Re-running the same export writes nothing.

  --export <file>   Huawei Health export JSON ("motion path detail data"); repeatable
  --dry-run         read-only: report what would happen, write nothing
  --no-update       never rewrite a workout that already exists
  --data-dir <dir>  Engine data dir (default: MUNDUS_DATA_DIR, else the OS one)
  --limit <n>       import only the first n workouts
  --json            machine-readable report on stdout
  -h, --help        this text

Exit codes: 0 nothing left to do, 1 some workout could not be imported,
2 the command line is wrong.`;

function fail(message) {
  const error = new Error(message);
  error.usage = true;
  throw error;
}

function parseArgs(argv) {
  const options = {
    exports: [],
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
      case "--export":
        options.exports.push(takeValue(index, "--export"));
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
  if (!options.help && options.exports.length === 0) fail("pass --export <file>");
  return options;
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
  const rows = [];
  const problems = [];
  for (const file of options.exports) {
    let text;
    try {
      text = await readFile(path.resolve(file), "utf8");
    } catch (error) {
      console.error(`cannot read ${file}: ${error.message}`);
      return 1;
    }
    let source;
    try {
      source = readExport(text);
    } catch (error) {
      console.error(`${file}: ${error.message}`);
      return 1;
    }
    rows.push(...source.rows);
    problems.push(...source.problems);
  }
  if (problems.length > 0) {
    console.error(`${problems.length} export entries cannot be imported:`);
    reportProblems(problems);
    return 1;
  }
  const built = buildWorkoutDrafts(rows);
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
    console.error("the export holds no activity");
    return 1;
  }

  const dataDir = options.dataDir ?? resolveDataDir();
  const lock = await readEngineLock(path.join(dataDir, LOCK_FILE_NAME));
  const client = createEngineClient({ lock, clientClass: "huawei-health-import" });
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
