/**
 * The shared run-state of the connector cards: which node each card targets,
 * the file picked per connector, the honest refusal of a bad one, and the
 * version draft of a remote run. Kept in one small module so the local rows
 * (connectorRun.tsx) and the remote rows (connectorRemote.tsx) share one
 * picked file and one error line instead of drifting apart.
 *
 * CONTRACT v2 (orchestrator-fixed): the run input is `{fileName, text}`
 * ONLY — the `id` field is removed everywhere; entries derive object ids
 * from the record's own identity digest, and `fileName` travels as metadata
 * only. A remote run carries the same `{fileName, text}` verbatim, with a
 * 1 MiB limit on the text — refused here with a clear error before anything
 * is sent.
 */
import { signal } from "nsh";
import { pickConnectorFile } from "../connectorFiles";
import type { PickedInput } from "../connectorFiles";

/** The node each connector card runs on: `""` is the local node, else a
 * paired remote's device id. */
export const nodePick = signal<Record<string, string>>({});

/** The file picked per connector (shared by the local and the remote rows). */
export const pickedFiles = signal<Record<string, PickedInput>>({});

/** The honest refusal of a picked file (picker failure, size limit). */
export const pickErrors = signal<Record<string, string>>({});

/** The version draft per connector (a remote run); absent means the prefill
 * — the version the local list reported. */
export const versionDrafts = signal<Record<string, string>>({});

/** The relay contract's limit on the text a remote run carries: 1 MiB. */
export const REMOTE_TEXT_LIMIT_BYTES = 1024 * 1024;

/** The honest refusal of a file too large for a remote run, else `null`. */
export function remoteTextRefusal(file: PickedInput): string | null {
  const bytes = new TextEncoder().encode(file.text).length;
  return bytes > REMOTE_TEXT_LIMIT_BYTES
    ? `Файл «${file.name}» слишком большой для удалённого запуска: лимит 1 МБ`
    : null;
}

/** Pick a file for a connector through the (possibly faked) picker and store
 * it; a picker failure lands in the card's error line, honestly. Raw content
 * only — the entry parses in-entry, so nothing is refused here. */
export async function pickFileFor(id: string): Promise<void> {
  try {
    const file = await pickConnectorFile(id);
    if (!file) return; // the user cancelled
    pickedFiles.set({ ...pickedFiles(), [id]: file });
    pickErrors.set({ ...pickErrors(), [id]: "" });
  } catch (cause) {
    pickErrors.set({
      ...pickErrors(),
      [id]: cause instanceof Error ? cause.message : String(cause),
    });
  }
}
