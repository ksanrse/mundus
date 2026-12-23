import type { NavGroup } from "./nsh-ui";

/**
 * Sidebar groups of the Manager. The first group answers "is my Mundus well",
 * the second where its data comes from and what that data weighs, the third the
 * machines and their data, and the last the app's own configuration.
 */
export const navigation: NavGroup[] = [
  // The server on its own: whether Mundus is well is a different question
  // from what it holds, so it sits above the first group.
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
  {
    id: "machines",
    entries: [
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
    id: "config",
    entries: [
      {
        route: "settings",
        label: "Настройки",
        icon: "gear",
        accent: "#777777",
        accentTo: "#777777",
      },
    ],
  },
];
