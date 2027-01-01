import { Image, signal, Text, View } from "nsh";
import { Button, SettingsSection, rowDivider } from "@/kit";
import { Icon } from "@/nsh-ui";
import { STORE_GUTTER } from "@/chrome";
import { Card, Page, SectionLabel } from "@/page";
import { ConnectorSearchBar, EmptyExternalServicesCard } from "@/serviceBadges";
import type { PageProps } from "@/commands";
import { ServiceLogo, ServiceRow } from "@/serviceLogo";
import registry from "@connectors/registry.json";

/**
 * The connector store: one tile per built-in or registry connector (`Obsidian`,
 * `Hevy`, `Huawei Health`). Clicking a tile navigates inside the same
 * Connector Store window rather than spawning a modal or extra window.
 */

export type ConnectorConnection = {
  type: "api" | "csv" | "scrape" | string;
  label: string;
  hint?: string;
  keyEnv?: string;
  keyFile?: string;
  /** Where the service hands out its API key, opened by the page's link button. */
  keyHelp?: string;
  run?: string;
};

export type Connector = {
  id: string;
  name: string;
  description: string;
  icon?: string;
  /** The service's own mark, relative to the repository root; the kit's glyph
   * (`icon`) is what a page that has no logo of its own falls back to. */
  logo?: string;
  /** Which way data flows: `"in"` — Mundus pulls from the service, `"out"` —
   * it also pushes to it. */
  sync?: string[];
  homepage?: string;
  connection: ConnectorConnection[];
};

export const CONNECTORS = registry.connectors as Connector[];

const OBSIDIAN_STORE_ENTRY: Connector = {
  id: "obsidian",
  name: "Obsidian",
  description: "Импорт хранилища: заметки, дневник, теги, связи и фото",
  icon: "logbook",
  logo: "manager/ui/assets/connectors/obsidian.svg",
  sync: ["in"],
  connection: [{ type: "vault", label: "Хранилище" }],
};

/** Search query filtering the connector store grid. */
export const storeSearch = signal("");

/** Whether the Engine holds a credential for `id` (never the credential). */
function connected(props: PageProps, id: string): boolean {
  return props.state().connectors?.[id]?.connected === true;
}

/** The store's section on the Sources page: enabled connectors when present,
 * or an illustrated empty card leading into the connector store. */
export function ConnectorStore(props: PageProps) {
  const colors = props.colors;
  const enabled = CONNECTORS.filter((connector) => connected(props, connector.id));
  if (!enabled.length) {
    return (
      <EmptyExternalServicesCard
        colors={colors}
        onOpenStore={() => props.onCommand("route", { route: "connectors" })}
      />
    );
  }
  return (
    <View>
      <SectionLabel colors={colors}>Внешние сервисы</SectionLabel>
      <Card colors={colors}>
        {enabled.map((connector, index) => (
          <ServiceRow
            key={connector.id}
            colors={colors}
            logo={connector.logo}
            fallback={connector.icon ?? "plug"}
            title={connector.name}
            last={index === enabled.length - 1}
            right={
              <Button
                compact
                colors={colors}
                label="Подключено"
                onPress={() => props.onCommand("route", { route: "connectors", id: connector.id })}
              />
            }
          />
        ))}
      </Card>
    </View>
  );
}

/** The store's grid: four columns to a row. A row that is not full shares them
 * out — one tile takes all four, two take two each, three take one, one and
 * two — so the block always reaches the card's edge. */
const GRID_COLUMNS = 4;
const CELL_HEIGHT = 76;
/** A service's own mark, at the size of an app tile's. */
const LOGO_SIZE = 28;

/** An arrow glyph of the store's own: the kit has no arrows, only chevrons. */
const ARROW_DOWN =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M12%204v14M6%2012l6%206%206-6%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";
const ARROW_UP =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M12%2020V6M6%2012l6-6%206%206%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";

/** How many of the row's four columns a tile takes, by how many tiles the row
 * holds: `[4]`, `[2, 2]`, `[1, 1, 2]`, `[1, 1, 1, 1]`. */
function columnSpans(count: number): number[] {
  if (count <= 1) return [GRID_COLUMNS];
  if (count === 2) return [2, 2];
  if (count === 3) return [1, 1, 2];
  return Array.from({ length: count }, () => 1);
}

function rows(connectors: Connector[]): Connector[][] {
  const out: Connector[][] = [];
  for (let i = 0; i < connectors.length; i += GRID_COLUMNS) {
    out.push(connectors.slice(i, i + GRID_COLUMNS));
  }
  return out;
}

/** The store home view: search bar + grid of connector tiles (no runtime wall
 * below). Clicking any tile navigates inside the Connector Store window. */
export function ConnectorStoreGrid(props: PageProps & { onSelect: (id: string) => void }) {
  const colors = props.colors;
  const storeItems = [OBSIDIAN_STORE_ENTRY, ...CONNECTORS];
  const filtered = () => {
    const q = storeSearch().trim().toLowerCase();
    if (!q) return storeItems;
    return storeItems.filter(
      (c) => c.name.toLowerCase().includes(q) || c.description.toLowerCase().includes(q),
    );
  };
  return (
    <Page colors={colors} top={10} gutter={STORE_GUTTER}>
      <ConnectorSearchBar
        colors={colors}
        value={storeSearch()}
        onChange={(next) => storeSearch.set(next)}
      />
      <SettingsSection colors={colors}>
        {filtered().length ? (
          rows(filtered()).map((row, rowIndex, all) => {
            const spans = columnSpans(row.length);
            return (
              <View
                key={rowIndex}
                class="flex-row"
                style={{
                  height: CELL_HEIGHT,
                  borderBottomWidth: rowIndex === all.length - 1 ? 0 : 1,
                  borderColor: rowDivider(colors),
                }}
              >
                {row.map((connector, cellIndex) => (
                  <View
                    key={connector.id}
                    class="relative flex-col items-center justify-center"
                    role="button"
                    accessibilityLabel={connector.name}
                    onPress={() => props.onSelect(connector.id)}
                    hoverStyle={{ backgroundColor: colors.raised }}
                    style={{
                      flexGrow: spans[cellIndex],
                      flexBasis: 0,
                      gap: 6,
                      cursor: "pointer",
                      borderRightWidth: cellIndex === row.length - 1 ? 0 : 1,
                      borderColor: rowDivider(colors),
                    }}
                  >
                    {connected(props, connector.id) ? (
                      <View
                        class="absolute items-center justify-center rounded-full"
                        style={{
                          top: 6,
                          right: 8,
                          paddingLeft: 8,
                          paddingRight: 8,
                          paddingTop: 2,
                          paddingBottom: 2,
                          backgroundColor: colors.success,
                        }}
                      >
                        <Text
                          style={{
                            fontSize: 10,
                            lineHeight: 12,
                            fontWeight: "600",
                            color: colors.background,
                          }}
                        >
                          Подключено
                        </Text>
                      </View>
                    ) : null}
                    <ServiceLogo
                      path={connector.logo}
                      fallback={connector.icon ?? "plug"}
                      fallbackColor={connected(props, connector.id) ? colors.accent : colors.muted}
                      size={LOGO_SIZE}
                      radius={6}
                    />
                    <Text style={{ fontSize: 13, color: colors.foreground }}>{connector.name}</Text>
                    {/* The tile's right end: the key when a credential is stored,
                      and the arrows of the data's direction. */}
                    <View class="absolute flex-row items-center" style={{ right: 12, gap: 8 }}>
                      {connected(props, connector.id) ? (
                        <View accessibilityLabel="Ключ подключён">
                          <Icon name="key" size={14} color={colors.accent} />
                        </View>
                      ) : null}
                      {(connector.sync ?? []).includes("in") ? (
                        <View accessibilityLabel="Мы принимаем данные от сервиса">
                          <Image
                            src={ARROW_DOWN}
                            style={{ width: 14, height: 14, tintColor: colors.muted }}
                          />
                        </View>
                      ) : null}
                      {(connector.sync ?? []).includes("out") ? (
                        <View accessibilityLabel="Мы отдаём сервису данные">
                          <Image
                            src={ARROW_UP}
                            style={{ width: 14, height: 14, tintColor: colors.muted }}
                          />
                        </View>
                      ) : null}
                    </View>
                  </View>
                ))}
              </View>
            );
          })
        ) : (
          <View class="items-center justify-center" style={{ paddingTop: 28, paddingBottom: 28 }}>
            <Text style={{ fontSize: 13, color: colors.muted }}>Ничего не найдено</Text>
          </View>
        )}
      </SettingsSection>
    </Page>
  );
}
