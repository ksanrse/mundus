// The convergence import bound to this connector: the shared engine in
// connectors/lib/converge.mjs with the huawei-health type id and source name
// fixed, so callers and tests name only what changes per run.

import { SOURCE, WORKOUT_TYPE_ID } from "./canonical.mjs";
import {
  classify as classifyWith,
  formatReport,
  runImport as runImportWith,
  stableJson,
} from "../lib/converge.mjs";

export { formatReport, stableJson };

export function classify({ existing, draft, allowUpdate = true }) {
  return classifyWith({ existing, draft, typeId: WORKOUT_TYPE_ID, source: SOURCE, allowUpdate });
}

export function runImport({ client, drafts, dryRun = false, allowUpdate = true, now }) {
  return runImportWith({
    client,
    drafts,
    typeId: WORKOUT_TYPE_ID,
    source: SOURCE,
    dryRun,
    allowUpdate,
    now,
  });
}
