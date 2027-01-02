export type ConnectorOAuthEntry = {
  connected: boolean;
  kind?: string;
  account?: string;
  dataOrigin?: string;
  siteId?: number;
};

export type ConnectorOAuthFlowState = {
  id: string;
  status: "idle" | "loading" | "exchanging" | "done" | "cancelled" | "awaiting_callback" | "error";
  authUrl?: string;
  error?: string;
  dataOrigin?: string;
  siteId?: number;
};

export type ConnectorOAuthSyncProgress = {
  group?: string;
  groupIndex?: number;
  groupTotal?: number;
  stream?: string;
  streamsDone?: number;
  streamsTotal?: number;
  pagesSynced?: number;
  metricsWritten?: number;
  objectsWritten?: number;
  recordsCount?: number;
};

export type ConnectorOAuthFileCounts = {
  create?: number;
  update?: number;
  skip?: number;
  conflict?: number;
  failed?: number;
};

export type ConnectorOAuthSyncResult = {
  streamsChecked?: number;
  streamsSynced?: number;
  pagesSynced?: number;
  metricsWritten?: number;
  objectsWritten?: number;
  recordsCount?: number;
  archivedPending?: string[];
  counts?: ConnectorOAuthFileCounts;
};

export type ConnectorOAuthSyncState = {
  id: string;
  status: "idle" | "running" | "done" | "error";
  mode?: "cloud" | "file";
  fileName?: string;
  durationMs?: number;
  error?: string;
  progress?: ConnectorOAuthSyncProgress;
  result?: ConnectorOAuthSyncResult;
};

/**
 * Which connectors hold a local credential (never the credential itself):
 * `{ [id]: { connected: true } }`, plus transient OAuth/check/sync slots.
 */
export type ConnectorsStateMap = Record<string, ConnectorOAuthEntry> & {
  /** The answer to the last `connectors.auth.check`, with its nonce. */
  check?: { id: string; ok: boolean; nonce: number };
  /** Live OAuth login progress for account-based connectors (never carries tokens). */
  oauth?: ConnectorOAuthFlowState;
  /** Live cloud sync or file import progress for OAuth connectors. */
  oauthSync?: ConnectorOAuthSyncState;
};
