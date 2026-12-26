/**
 * The file a connector run eats, picked with the system's own picker.
 * CONTRACT v3 (streaming import): the picker NEVER reads the whole file —
 * it hands back a handle whose windows are read on demand through
 * `File.slice` (`readWindow`), so a 500 MiB export never buffers in the UI.
 * The one-shot path (small files, backward compat) reads through
 * `readAll`, itself a single `File.slice` read — `file.text()` whole-file is
 * never called anywhere.
 *
 * The picker sits behind `setConnectorFilePicker` so a headless test (or a
 * probe) substitutes a fake and no native dialog is ever opened off a
 * desktop. The production default is `Picker.pickFiles` from `nsh`.
 *
 * RUN INPUT CONTRACT v2 (unchanged): a run's `main(input)` receives
 * `{fileName, text}` ONLY — raw file content as text, `fileName` as metadata;
 * entries derive object ids from the record's identity digest. The UI sends
 * raw text and never pre-parses: a bad export file's parse failure comes
 * back in the run answer and the result row shows it honestly. A streaming
 * import (contract v3) sends the same text window by window — see
 * `connectorStream.ts`.
 */
import { Picker } from "nsh";

/** A picked file, unread: its name, its byte size, and the readers. */
export type PickedFile = {
  name: string;
  size: number;
  /** Bytes `[offset, offset+length)` of the file, read through `File.slice`. */
  readWindow: (offset: number, length: number) => Promise<Uint8Array>;
  /** The whole content as text — one `File.slice` read; for the one-shot
   * path (small files) only, never for streaming. */
  readAll: () => Promise<string>;
};

/** The file types one pick offers. */
export type PickFilters = { name: string; extensions: string[] }[];

/** The picker behind the section: the system's, or a test's fake. */
export type ConnectorFilePicker = (filters: PickFilters) => Promise<PickedFile | null>;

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
  const file = first.file;
  return {
    name: first.name,
    size: first.size,
    readWindow: async (offset, length) =>
      new Uint8Array(await file.slice(offset, offset + length).arrayBuffer()),
    readAll: () => file.slice(0, file.size).text(),
  };
};

let impl: ConnectorFilePicker = systemPick;

/** Substitute the picker (a headless test's fake); `null` restores the
 * system's. */
export function setConnectorFilePicker(next: ConnectorFilePicker | null) {
  impl = next ?? systemPick;
}

/** Open the system's picker for one file of the connector's kind. The file
 * is NOT read here — only its handle is returned. */
export function pickConnectorFile(id: string): Promise<PickedFile | null> {
  return impl(
    isJsonFile(id)
      ? [{ name: "JSON", extensions: ["json"] }]
      : [{ name: "CSV", extensions: ["csv"] }],
  );
}

/** The run input a file's content becomes: `{fileName, text}` ONLY
 * (contract v2 — no `id`; entries derive object ids from the record's
 * identity digest). Raw — the entry parses in-entry. */
export function fileInput(fileName: string, text: string): Record<string, unknown> {
  return { fileName, text };
}

/** A byte count as a short human string («512 Б», «12,5 КБ», «1,2 МБ»). */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} Б`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1).replace(".", ",")} КБ`;
  return `${(bytes / (1024 * 1024)).toFixed(1).replace(".", ",")} МБ`;
}
