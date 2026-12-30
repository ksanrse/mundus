import { Manager } from "@/native";

export type BridgeEvents = Record<string, (data: any) => void>;

/**
 * Поднимает мост и раздаёт его события: сначала `start` отдаёт состояние для
 * первого кадра (`null` — моста нет), затем каждая пачка `nextEvents` несёт пары `[имя, данные]`.
 * Пустая пачка значит, что моста нет.
 */
export function startBridge(events: BridgeEvents): () => void {
  let alive = true;
  void (async () => {
    try {
      const first = Manager.start();
      if (!first) return;
      events.state?.(first);
      for (;;) {
        const batch = (await Manager.nextEvents()) as [string, unknown][];
        if (!alive || batch.length === 0) return;
        for (const [name, data] of batch) events[name]?.(data);
      }
    } catch (error) {
      console.error("bridge", error);
    }
  })();
  return () => {
    alive = false;
  };
}

/** Команда мосту: имя и JSON-аргументы. */
export function bridgeCommand(name: string, args: unknown = {}): void {
  try {
    Manager.command(name, args as never);
  } catch {
    /* В предпросмотре и на снимках Rust-стороны нет. */
  }
}
