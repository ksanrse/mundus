/**
 * The shared run-state of the connector cards: which node each card targets,
 * the file picked per connector, the honest refusal of a bad one, and the
 * version draft of a remote run. Kept in one small module so the local rows
 * (connectorRun.tsx) and the remote rows (connectorRemote.tsx) share one
 * picked file and one error line instead of drifting apart.
 *
 * CONTRACT v2 (run input): `{fileName, text}` ONLY — the `id` field is
 * removed everywhere; entries derive object ids from the record's identity
 * digest, and `fileName` travels as metadata only.
 *
 * CONTRACT v3 (streaming import): the picked file is an unread handle
 * (`PickedFile`) read through `File.slice` windows — see `connectorFiles.ts`
 * and `connectorStream.ts`. Size routing lives in the remote rows: up to
 * 1 MiB one-shot (backward compat), over 1 MiB streaming, over 512 MiB
 * refused.
 */
import { signal } from "nsh";
import { pickConnectorFile } from "../connectorFiles";
import type { PickedFile } from "../connectorFiles";

/** The node each connector card runs on: `""` is the local node, else a
 * paired remote's device id. */
export const nodePick = signal<Record<string, string>>({});

/** The file picked per connector (shared by the local and the remote rows). */
export const pickedFiles = signal<Record<string, PickedFile>>({});

/** The honest refusal of a picked file (picker failure, size cap). */
export const pickErrors = signal<Record<string, string>>({});

/** The version draft per connector (a remote run); absent means the prefill
 * — the version the local list reported. */
export const versionDrafts = signal<Record<string, string>>({});

/** Pick a file for a connector through the (possibly faked) picker and store
 * its handle; a picker failure lands in the card's error line, honestly. The
 * file is NOT read here — windows are read on demand at send time. */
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
