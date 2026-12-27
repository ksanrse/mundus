/**
 * Pretend devices for dev builds: typing 1–5 as the pairing code adds a device
 * of that platform, so the Devices page can be looked at without a second
 * machine. They live beside the Engine's state, not in it — the poller replaces
 * that state whole and would drop them.
 */
import { signal } from "nsh";
import type { CommandArgs } from "@/commands";
import type { DeviceRow, ManagerState } from "@/state";
import { isDevBuild } from "@/updateModel";

const DEV_DEVICES: Record<string, { platform: string; name: string }> = {
  "1": { platform: "windows", name: "Windows-ПК" },
  "2": { platform: "macos", name: "MacBook" },
  "3": { platform: "linux", name: "Linux-сервер" },
  "4": { platform: "android", name: "Pixel" },
  "5": { platform: "ios", name: "iPhone" },
};

const ID_PREFIX = "dev-device-";
const devPeers = signal<DeviceRow[]>([]);
let nextId = 1;

/** The Engine's devices, and on a dev build the pretend ones after them. */
export function effectivePeers(state: ManagerState): DeviceRow[] {
  return isDevBuild(state) ? [...state.sync.peers, ...devPeers()] : state.sync.peers;
}

export function resetDevDevices(): void {
  devPeers.set([]);
}

/** Takes the pairing commands meant for pretend devices; true when handled.
 * Any other code or id goes on to the Engine, so real pairing works in dev. */
export function handleDevDeviceCommand(
  name: string,
  args: CommandArgs,
  state: ManagerState,
): boolean {
  if (!isDevBuild(state)) return false;
  if (name === "connect.code") {
    const device = DEV_DEVICES[String(args.value ?? "").trim()];
    if (!device) return false;
    const id = `${ID_PREFIX}${nextId}`;
    nextId += 1;
    devPeers.set([...devPeers(), { ...device, id, status: "online", current: false }]);
    return true;
  }
  if (name === "device.unlink" && args.id?.startsWith(ID_PREFIX)) {
    devPeers.set(devPeers().filter((peer) => peer.id !== args.id));
    return true;
  }
  return false;
}
