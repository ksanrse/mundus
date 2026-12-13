import { mount, View } from "nsh";
import { Window } from "nsh/desktop";
import { cobaltFoundry } from "../nsh-ui";
import { demoState } from "../state";
import type { ManagerState, StoragePart } from "../state";
import { StoragePage } from "../pages/storage";

/** The Engine's own parts, as the demo machine would have them. */
const parts: StoragePart[] = [
  {
    id: "database",
    label: "База данных",
    description: "Рабочая база ARK",
    bytes: 2_400_000_000,
    size: "2.4 ГБ",
    detail: [
      { id: "objects", label: "Объекты", description: "", bytes: 1_900_000_000, size: "1.9 ГБ" },
      {
        id: "free_pages",
        label: "Свободные страницы",
        description: "",
        bytes: 500_000_000,
        size: "500 МБ",
      },
    ],
  },
  {
    id: "packages",
    label: "Пакеты",
    description: "Локальные ИИ-модели",
    bytes: 900_000_000,
    size: "900 МБ",
    cleanable: true,
  },
  { id: "file_index", label: "Индекс файлов", description: "", bytes: 600_000_000, size: "600 МБ" },
  {
    id: "usage_tracker",
    label: "Учёт активности",
    description: "",
    bytes: 320_000_000,
    size: "320 МБ",
    cleanable: true,
  },
  { id: "installations", label: "Установки", description: "", bytes: 220_000_000, size: "220 МБ" },
  {
    id: "logs",
    label: "Журналы",
    description: "",
    bytes: 90_000_000,
    size: "90 МБ",
    cleanable: true,
  },
  { id: "types", label: "Типы", description: "", bytes: 40_000_000, size: "40 МБ" },
  {
    id: "updates",
    label: "Обновления",
    description: "",
    bytes: 30_000_000,
    size: "30 МБ",
    cleanable: true,
  },
];

const state: ManagerState = {
  ...demoState,
  storage: { size: "4.6 ГБ", parts },
};

function Probe() {
  // The capture runs on a real window (`nsh test --target windows`); park it far
  // off-screen at once, the way `Modals.test.tsx` does, so a capture run never
  // covers the desktop. Screenshots still read the window's content.
  Window.setFrame({ origin: { x: -20000, y: -20000 } });
  return (
    <View class="w-full h-full" style={{ backgroundColor: cobaltFoundry.background }}>
      <StoragePage colors={cobaltFoundry} state={() => state} onCommand={() => {}} />
    </View>
  );
}

mount(Probe);
