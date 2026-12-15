import { Image, signal, Text, View } from "nsh";
import type { ImageAsset } from "nsh";
import { CardRow, Icon, PillButton, TextInput } from "../nsh-ui";
import { Card, Page, SectionLabel } from "../page";
import { Modal, note } from "../modal";
import type { PageProps } from "../commands";
import { TITLEBAR_HEIGHT } from "../chrome";
import hevyLogo from "../assets/connectors/hevy.png";
import registry from "../../../connectors/registry.json";

/**
 * The connector store: one card per connector of `connectors/registry.json`,
 * each with the ways it can be connected — an API key stored locally, a CSV
 * import, a scraping session. The card says the type; «Подключить» opens the
 * dialog for the connector's first connection type.
 */

export type ConnectorConnection = {
  type: "api" | "csv" | "scrape" | string;
  label: string;
  hint?: string;
  keyEnv?: string;
  keyFile?: string;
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
  homepage?: string;
  connection: ConnectorConnection[];
};

export const CONNECTORS = registry.connectors as Connector[];

/** The marks the registry names, bundled by a static import apiece — the
 * bundler resolves an asset at build time, not from a path in JSON. */
const LOGOS: Record<string, ImageAsset> = {
  "connectors/hevy/icon.png": hevyLogo,
};

/** The connector whose connect dialog is open, and the key being typed. */
export const connectFor = signal<string | null>(null);
export const keyDraft = signal("");

/** Whether the Engine holds a credential for `id` (never the credential). */
function connected(props: PageProps, id: string): boolean {
  return props.state().connectors?.[id]?.connected === true;
}

/** The store's section on the Sources page: only the connectors that are on,
 * no description under the name — a source is a name and its state here. */
export function ConnectorStore(props: PageProps) {
  const colors = props.colors;
  const enabled = CONNECTORS.filter((connector) => connected(props, connector.id));
  return (
    <View>
      <SectionLabel colors={colors}>Внешние сервисы</SectionLabel>
      <Card colors={colors}>
        {enabled.length ? (
          enabled.map((connector, index) => (
            <CardRow
              key={connector.id}
              colors={colors}
              icon={(connector.icon ?? "plug") as never}
              iconFill={colors.raised}
              accent={colors.accent}
              title={connector.name}
              last={index === enabled.length - 1}
              right={
                <PillButton
                  colors={colors}
                  tone="neutral"
                  label="Подключено"
                  onPress={() => {
                    keyDraft.set("");
                    connectFor.set(connector.id);
                  }}
                />
              }
            />
          ))
        ) : (
          <CardRow
            colors={colors}
            icon="globe"
            iconFill={colors.raised}
            accent={colors.muted}
            title="Пока ничего не подключено"
            subtitle="Магазин коннекторов — кнопкой внизу"
            last
          />
        )}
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

/** The bundled mark of `connector`, when the registry names one. */
function LOGO_OF(connector: Connector): ImageAsset | undefined {
  return connector.logo ? LOGOS[connector.logo] : undefined;
}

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

/** The store page: the connectors as a grid of tiles. The sidebar is slid away
 * on this route (`App.tsx`), and the page starts below the window's own chrome. */
export function ConnectorStorePage(props: PageProps) {
  const colors = props.colors;
  const open = (connector: Connector) => {
    keyDraft.set("");
    connectFor.set(connector.id);
  };
  return (
    <Page colors={colors} title="Магазин коннекторов" top={TITLEBAR_HEIGHT}>
      <Card colors={colors}>
        {rows(CONNECTORS).map((row, rowIndex, all) => {
          const spans = columnSpans(row.length);
          return (
            <View
              key={rowIndex}
              class="flex-row"
              style={{
                height: CELL_HEIGHT,
                borderBottomWidth: rowIndex === all.length - 1 ? 0 : 1,
                borderColor: colors.border,
              }}
            >
              {row.map((connector, cellIndex) => (
                <View
                  key={connector.id}
                  class="flex-col items-center justify-center"
                  role="button"
                  accessibilityLabel={connector.name}
                  onPress={() => open(connector)}
                  hoverStyle={{ backgroundColor: colors.raised }}
                  style={{
                    flexGrow: spans[cellIndex],
                    flexBasis: 0,
                    gap: 6,
                    cursor: "pointer",
                    borderRightWidth: cellIndex === row.length - 1 ? 0 : 1,
                    borderColor: colors.border,
                  }}
                >
                  {LOGO_OF(connector) ? (
                    <Image
                      src={LOGO_OF(connector)}
                      style={{ width: LOGO_SIZE, height: LOGO_SIZE, borderRadius: 6 }}
                    />
                  ) : (
                    <Icon
                      name={(connector.icon ?? "plug") as never}
                      size={16}
                      color={connected(props, connector.id) ? colors.accent : colors.muted}
                    />
                  )}
                  <Text style={{ fontSize: 13, color: colors.foreground }}>{connector.name}</Text>
                </View>
              ))}
            </View>
          );
        })}
      </Card>
    </Page>
  );
}

/** The connect dialog for one connector, called inline while `connectFor` names
 * it: the connection type decides the body — an API key field, or the command
 * for a file/offline type. */
export function ConnectorDialog(props: PageProps) {
  const colors = props.colors;
  const connector = CONNECTORS.find((entry) => entry.id === connectFor());
  if (!connector) return null;
  const api = connector.connection.find((way) => way.type === "api");
  const other = connector.connection.find((way) => way.type !== "api");
  const close = () => connectFor.set(null);
  const save = () => {
    const key = keyDraft().trim();
    if (!key) return;
    props.onCommand("connector.auth", { id: connector.id, key });
    close();
  };
  return (
    <Modal
      title={`Подключить ${connector.name}`}
      colors={colors}
      onDismiss={close}
      footer={
        api ? (
          <>
            <PillButton colors={colors} label="Отмена" onPress={close} />
            <PillButton
              colors={colors}
              tone="accent"
              label="Сохранить ключ"
              disabled={!keyDraft().trim()}
              onPress={save}
            />
          </>
        ) : (
          <PillButton colors={colors} label="Готово" onPress={close} />
        )
      }
    >
      {api ? (
        <View style={{ gap: 8 }}>
          <TextInput
            colors={colors}
            value={keyDraft()}
            placeholder={`${api.keyEnv ?? "API key"} — хранится локально`}
            accessibilityLabel="API-ключ"
            onChange={(value) => keyDraft.set(value)}
          />
          {note(colors, api.hint ?? "Ключ хранится в data dir движка и наружу не уходит.")}
          {api.run ? (
            <Text class="font-mono" style={{ fontSize: 11, color: colors.muted }}>
              {api.run}
            </Text>
          ) : null}
        </View>
      ) : other ? (
        <View style={{ gap: 8 }}>
          {note(colors, other.hint ?? "")}
          {other.run ? (
            <Text class="font-mono" style={{ fontSize: 11, color: colors.muted }}>
              {other.run}
            </Text>
          ) : null}
        </View>
      ) : null}
    </Modal>
  );
}
