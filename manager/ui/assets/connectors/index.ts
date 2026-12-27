import type { ImageAsset } from "nsh";
import appleHealth from "@/assets/connectors/apple-health.png";
import hevy from "@/assets/connectors/hevy.png";
import obsidian from "@/assets/connectors/obsidian.svg";
import steam from "@/assets/connectors/steam.svg";

/** Shared brand assets for integrations, reused by the Sources empty state and
 * the connector store tiles. */
export const CONNECTOR_ICONS = {
  appleHealth,
  hevy,
  obsidian,
  steam,
} as const;

/** Static map from `connectors/registry.json` logo paths to bundled assets. */
export const CONNECTOR_LOGOS: Record<string, ImageAsset> = {
  "connectors/apple-health/icon.png": appleHealth,
  "connectors/hevy/icon.png": hevy,
  "connectors/obsidian/icon.svg": obsidian,
  "connectors/steam/icon.svg": steam,
};
