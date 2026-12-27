import { demoState } from "@/state";

globalThis.__MUNDUS_MANAGER_INITIAL__ = {
  ...demoState,
  engine: { ...demoState.engine, version: "0.1.0" },
  sync: { ...demoState.sync, running: false, peers: [] },
  connectors: {},
};
