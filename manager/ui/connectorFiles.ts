/**
 * The file a connector run eats, picked with the system's own picker and read
 * here in the UI — no sample input anywhere: a run either carries a real
 * file's content or does not happen.
 *
 * The picker sits behind `setConnectorFilePicker` so a headless test (or a
 * probe) substitutes a fake and no native dialog is ever opened off a
 * desktop. The production default is `Picker.pickFiles` from `nsh`.
 *
 * RUN INPUT CONTRACT (orchestrator-fixed, turn 4): a local run's `main(input)`
 * receives `{fileName, text, id?}` — the RAW file content as text (CSV text
 * for hevy, export JSON text for huawei-health) plus an optional `id` seed.
 * Entries parse minimally in-entry (CSV split / JSON.parse are small); full
 * canonicalization (units, named-month dates) remains a documented limitation
 * of the in-node slice — the Node CLI path keeps the full pipeline. The UI
 * therefore sends raw text and never pre-parses: a bad export file's parse
 * failure comes back in the run answer and the result row shows it honestly.
 *
 * The `id` seed makes object ids deterministic so a repeat import converges
 * (upsert, no duplicates — the conn-runtime PR #392 E2E pins `input.id` as
 * the derivation source). The UI seeds it with the picked file's name: stable
 * across repeat imports of the same file, which is the convergence case.
 * Deriving per-row object ids from the seed is the entry's job.
 *
 * A remote activation carries NO input at all (the PR #387 relay route takes
 * none) — see `connectorsAsk.ts`.
 */
import { Picker } from "nsh";

/** A picked file, read: its bare name and its whole text. */
export type PickedInput = { name: string; text: string };

/** The file types one pick offers. */
export type PickFilters = { name: string; extensions: string[] }[];

/** The picker behind the section: the system's, or a test's fake. */
export type ConnectorFilePicker = (filters: PickFilters) => Promise<PickedInput | null>;

/** Connectors whose picked file is a JSON document (picker filter + label
 * only — the UI never parses it; the entry does). */
const JSON_FILE = new Set(["huawei-health"]);

/** Whether the connector's picked file is a JSON document. */
export function isJsonFile(id: string): boolean {
  return JSON_FILE.has(id);
}

const systemPick: ConnectorFilePicker = async (filters) => {
  const picked = await Picker.pickFiles({ filters, multiple: false });
  const first = picked[0];
  if (!first) return null; // the user cancelled
  if (first.status !== "read" || !first.file) {
    throw new Error(`Файл «${first.name}» слишком большой — выберите файл поменьше`);
  }
  return { name: first.name, text: await first.file.text() };
};

let impl: ConnectorFilePicker = systemPick;

/** Substitute the picker (a headless test's fake); `null` restores the
 * system's. */
export function setConnectorFilePicker(next: ConnectorFilePicker | null) {
  impl = next ?? systemPick;
}

/** Open the system's picker for one file of the connector's kind. */
export function pickConnectorFile(id: string): Promise<PickedInput | null> {
  return impl(
    isJsonFile(id)
      ? [{ name: "JSON", extensions: ["json"] }]
      : [{ name: "CSV", extensions: ["csv"] }],
  );
}

/** The run input a picked file becomes: the raw content as text plus the
 * file name, seeded with the name for deterministic object ids (repeat
 * import of the same file converges). Raw — the entry parses in-entry. */
export function fileInput(picked: PickedInput): Record<string, unknown> {
  return { fileName: picked.name, text: picked.text, id: picked.name };
}
