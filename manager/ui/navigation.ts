import type { NavGroup } from "@/nsh-ui";

/**
 * Sidebar groups of the Manager, structured after Rex: Server stands alone at
 * the top, followed by General + Devices, and then the data/activity pages.
 */
export const navigation: NavGroup[] = [
  {
    id: "server",
    entries: [
      {
        route: "server",
        label: "Сервер",
        icon: "server",
        accent: "#3b82f6",
        accentTo: "#359ecb",
      },
    ],
  },
  {
    id: "general",
    entries: [
      {
        route: "settings",
        label: "Общие",
        icon: "gear",
        accent: "#777777",
        accentTo: "#777777",
      },
      {
        route: "devices",
        label: "Девайсы",
        icon: "monitor",
        accent: "#1784fc",
        accentTo: "#15b8a4",
      },
    ],
  },
  {
    id: "running",
    entries: [
      {
        route: "sources",
        label: "Источники",
        icon: "globe",
        accent: "#915bfc",
        accentTo: "#fb3499",
      },
      {
        // The store is reached by the long button on the Sources page, not by
        // a sidebar row — the sidebar slides away on it.
        route: "connectors",
        label: "Магазин коннекторов",
        icon: "apps",
        accent: "#915bfc",
        accentTo: "#fb3499",
      },
      {
        route: "storage",
        label: "Хранилище",
        icon: "database",
        accent: "#15b8a4",
        accentTo: "#1784fc",
      },
      {
        route: "activity",
        label: "Активность",
        icon: "pulse",
        accent: "#fa6710",
        accentTo: "#fc2d3e",
      },
    ],
  },
];

/** The human-readable title of a route for the top titlebar. */
export function routeTitle(page: string): string {
  if (page === "obsidian-import") return "Импорт из Obsidian";
  for (const group of navigation) {
    const match = group.entries.find((entry) => entry.route === page);
    if (match) return match.label;
  }
  return "Сервер";
}
