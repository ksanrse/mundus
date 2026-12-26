/**
 * The file a connector run eats, picked with the system's own picker and read
 * here in the UI — no sample input anywhere: a run either carries a real
 * file's content or does not happen.
 *
 * The picker sits behind `setConnectorFilePicker` so a headless test (or a
 * probe) substitutes a fake and no native dialog is ever opened off a
 * desktop. The production default is `Picker.pickFiles` from `nsh`.
 *
 * RUN INPUT CONTRACT v2 (orchestrator-fixed, reviewer-mandated): a local
 * run's `main(input)` receives `{fileName, text}` ONLY — the raw file content
 * as text (CSV text for hevy, export JSON text for huawei-health). The `id`
 * field is REMOVED from the contract everywhere: entries derive object ids
 * from the record's own identity digest ("hevy-workout-<digest>",
 * "huawei-health-workout-<digest>"), so a repeat import or an overlapping
 * export converges with no duplicates, and a rename cannot fork them.
 * `fileName` travels as METADATA only. Entries parse minimally in-entry
 * (CSV split / JSON.parse are small); full canonicalization (units,
 * named-month dates) remains a documented limitation of the in-node slice —
 * the Node CLI path keeps the full pipeline. The UI therefore sends raw text
 * and never pre-parses: a bad export file's parse failure comes back in the
 * run answer and the result row shows it honestly.
 *
 * A remote run carries the same `{fileName, text}` verbatim (contract v2
 * shape `{id, node, version, input?}`), data text only, 1 MiB at most — see
 * `pages/connectorRunState.ts` for the limit and `pages/connectorRemote.tsx`
 * for the rows.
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
 * file name as metadata — `{fileName, text}` ONLY (contract v2: no `id`;
 * entries derive object ids from the record's identity digest). Raw — the
 * entry parses in-entry. */
export function fileInput(picked: PickedInput): Record<string, unknown> {
  return { fileName: picked.name, text: picked.text };
}
