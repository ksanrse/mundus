/**
 * The file a connector run eats, picked with the system's own picker and read
 * here in the UI — no sample input anywhere: a run either carries a real
 * file's content or does not happen.
 *
 * The picker sits behind `setConnectorFilePicker` so a headless test (or a
 * probe) substitutes a fake and no native dialog is ever opened off a
 * desktop. The production default is `Picker.pickFiles` from `nsh`.
 *
 * The input object a run carries is the UI-side half of the connector
 * entry's contract (`main(input)` in the node's QuickJS VM, PR #385): the
 * bridge refuses a non-object input, so a picked file travels under a named
 * key — raw text for a CSV export, the parsed document for a JSON export
 * (a file that does not parse is refused here, honestly, before any ask).
 * The exact key names are listed in `INPUT_KEY` and flagged in the PR for
 * the connectors-runtime worker to match on the entry side.
 */
import { Picker } from "nsh";

/** A picked file, read: its bare name and its whole text. */
export type PickedInput = { name: string; text: string };

/** The file types one pick offers. */
export type PickFilters = { name: string; extensions: string[] }[];

/** The picker behind the section: the system's, or a test's fake. */
export type ConnectorFilePicker = (filters: PickFilters) => Promise<PickedInput | null>;

/** The input key a connector's run reads its file under. */
const INPUT_KEY: Record<string, string> = {
  hevy: "csv",
  "huawei-health": "export",
};

/** Connectors whose picked file is a JSON document, parsed here. */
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
    JSON_FILE.has(id)
      ? [{ name: "JSON", extensions: ["json"] }]
      : [{ name: "CSV", extensions: ["csv"] }],
  );
}

/** The run input a picked file becomes for `id`: the parsed document for a
 * JSON export, the raw text otherwise. A JSON file that does not parse is
 * refused with an honest message — no ask goes out. */
export function fileInput(
  id: string,
  picked: PickedInput,
): { ok: true; input: Record<string, unknown> } | { ok: false; error: string } {
  const key = INPUT_KEY[id] ?? "content";
  if (JSON_FILE.has(id)) {
    try {
      return { ok: true, input: { fileName: picked.name, [key]: JSON.parse(picked.text) } };
    } catch {
      return {
        ok: false,
        error: `Файл «${picked.name}» не разобрался как JSON — проверьте, что это файл экспорта`,
      };
    }
  }
  return { ok: true, input: { fileName: picked.name, [key]: picked.text } };
}
