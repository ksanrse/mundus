// Import as a convergence, not a stream of writes: read what the Engine holds
// for the ids an export maps to, decide per object, then write only what
// differs. Shared by the connectors that write `core.workout`-shaped objects;
// each connector binds it to its own type id and source name.
//
// Two properties the rest of a connector relies on:
//   * the id is derived from the workout identity, so a re-run targets the same
//     objects and the same input produces no writes at all;
//   * every write carries `expectedSnapshot` read immediately before it, so a
//     concurrent edit fails as a conflict instead of being overwritten.

const ID_CHUNK = 100;

/** Key-sorted JSON, for comparing a stored object with what we would write. */
export function stableJson(value) {
  if (Array.isArray(value)) return `[${value.map(stableJson).join(",")}]`;
  if (value !== null && typeof value === "object") {
    const entries = Object.keys(value)
      .sort()
      .map((key) => `${JSON.stringify(key)}:${stableJson(value[key])}`);
    return `{${entries.join(",")}}`;
  }
  return JSON.stringify(value ?? null);
}

function samePayload(existing, draft) {
  return (
    stableJson(existing.propsJson) === stableJson(draft.props) &&
    stableJson(existing.contentJson) === stableJson(draft.content)
  );
}

/**
 * `create`, `update`, `skip` or `conflict`. `conflict` covers every case where
 * the id belongs to data this importer did not write: the importer never takes
 * an object over.
 */
export function classify({ existing, draft, typeId, source, allowUpdate = true }) {
  if (existing === undefined || existing === null) return { action: "create" };
  if (existing.typeId !== typeId) {
    return { action: "conflict", reason: `id is already a ${existing.typeId} object` };
  }
  const props = existing.propsJson ?? {};
  if (props.source !== source) {
    return {
      action: "conflict",
      reason: `id is already an object with source ${String(props.source)}`,
    };
  }
  if (props.sourceId !== draft.sourceId) {
    return {
      action: "conflict",
      reason: "id is already an object imported from another export",
    };
  }
  if (samePayload(existing, draft)) return { action: "skip", reason: "unchanged" };
  if (!allowUpdate) return { action: "skip", reason: "changed, updates disabled" };
  return { action: "update" };
}

async function readExisting(client, ids) {
  const found = new Map();
  for (let offset = 0; offset < ids.length; offset += ID_CHUNK) {
    const chunk = ids.slice(offset, offset + ID_CHUNK);
    const objects = (await client.call("objects.list", { ids: chunk })) ?? [];
    for (const object of objects) found.set(object.id, object);
  }
  return found;
}

function objectForWrite({ draft, type, existing, updatedAt }) {
  const renamed =
    existing !== undefined && typeof existing.title === "string" && existing.title !== "";
  return {
    id: draft.objectId,
    typeId: type.typeId,
    typeVersion: type.version,
    // A title someone changed in the app is theirs; the import only adds data.
    title: renamed ? existing.title : draft.title,
    contentJson: draft.content,
    propsJson: draft.props,
    createdAt: existing?.createdAt ?? draft.createdAt,
    updatedAt,
    deletedAt: null,
  };
}

/**
 * Plans every draft, then applies the plan unless `dryRun`. `client` is any
 * object with `call(operation, params)` — the Engine client in production, a
 * recording stub in tests.
 */
export async function runImport({
  client,
  drafts,
  typeId,
  source,
  dryRun = false,
  allowUpdate = true,
  now = () => new Date().toISOString(),
}) {
  const type = await client.call("types.get", { typeId });
  const registration = {
    typeId: type?.summary?.typeId ?? typeId,
    version: type?.definition?.version,
  };
  if (typeof registration.version !== "string" || registration.version === "") {
    throw new Error(`Engine returned no registration for ${typeId}`);
  }

  const existing = await readExisting(
    client,
    drafts.map((draft) => draft.objectId),
  );
  const items = drafts.map((draft) => {
    const stored = existing.get(draft.objectId);
    const decision = classify({ existing: stored, draft, typeId, source, allowUpdate });
    return { draft, stored, action: decision.action, reason: decision.reason ?? "" };
  });

  const counts = { create: 0, update: 0, skip: 0, conflict: 0 };
  const failures = [];
  if (!dryRun) {
    for (const item of items) {
      if (item.action !== "create" && item.action !== "update") continue;
      try {
        const snapshot = await client.call("objects.snapshot", { id: item.draft.objectId });
        if (item.action === "create" && snapshot?.exists === true) {
          item.action = "conflict";
          item.reason = "the object appeared while the import was running";
          continue;
        }
        if (item.action === "update") {
          const id = item.draft.objectId;
          const current = (await readExisting(client, [id])).get(id);
          if (!current || stableJson(current) !== stableJson(item.stored)) {
            item.action = "conflict";
            item.reason = "the object changed while the import was running";
            continue;
          }
        }
        await client.call("objects.upsert", {
          object: objectForWrite({
            draft: item.draft,
            type: registration,
            existing: item.action === "update" ? item.stored : undefined,
            updatedAt: now(),
          }),
          expectedSnapshot: snapshot,
        });
      } catch (error) {
        failures.push({ id: item.draft.objectId, message: error.message });
        item.action = "failed";
        item.reason = error.message;
      }
    }
  }
  for (const item of items) {
    if (item.action in counts) counts[item.action] += 1;
  }
  return { type: registration, items, counts, failures, dryRun, planned: dryRun };
}

/** The one-line-per-workout report, stable enough to diff between runs. */
export function formatReport(result) {
  const lines = [];
  for (const item of result.items) {
    const label = item.draft.title;
    const detail = item.reason === "" ? "" : ` (${item.reason})`;
    lines.push(`${item.action.padEnd(9)} ${item.draft.objectId} ${label}${detail}`);
  }
  const { create, update, skip, conflict } = result.counts;
  const failed = result.items.filter((item) => item.action === "failed").length;
  lines.push(
    `${result.dryRun ? "dry run: " : ""}create ${create}, update ${update}, skip ${skip}, ` +
      `conflict ${conflict}${failed > 0 ? `, failed ${failed}` : ""}`,
  );
  return lines.join("\n");
}
