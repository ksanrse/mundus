import { signal, Text, View } from "nsh";
import { CardRow, Icon, PillButton, TextInput } from "../nsh-ui";
import { Card, Page, SectionLabel } from "../page";
import { Modal, note } from "../modal";
import type { PageProps } from "../commands";
import { TITLEBAR_HEIGHT } from "../chrome";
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
  homepage?: string;
  connection: ConnectorConnection[];
};

export const CONNECTORS = registry.connectors as Connector[];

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

/** The store's grid: four tiles to a row, the last one asking for the service
 * that is not there yet. */
const GRID_COLUMNS = 4;
const CELL_HEIGHT = 56;

type Cell = { kind: "connector"; connector: Connector } | { kind: "missing" } | null;

/** The tiles in rows of `GRID_COLUMNS`, the last row padded so every tile keeps
 * the same width — the grid reads as one block rather than a row that stretches
 * when a service is added. */
function rows(cells: Cell[]): Cell[][] {
  const out: Cell[][] = [];
  for (let i = 0; i < cells.length; i += GRID_COLUMNS) {
    const row: Cell[] = cells.slice(i, i + GRID_COLUMNS);
    while (row.length < GRID_COLUMNS) row.push(null);
    out.push(row);
  }
  return out;
}

/** The store page: the connectors as a grid of tiles. The sidebar is slid away
 * on this route (`App.tsx`), and the page starts below the window's own chrome. */
export function ConnectorStorePage(props: PageProps) {
  const colors = props.colors;
  const cells: Cell[] = [
    ...CONNECTORS.map((connector) => ({ kind: "connector", connector }) as Cell),
    { kind: "missing" },
  ];
  const open = (connector: Connector) => {
    keyDraft.set("");
    connectFor.set(connector.id);
  };
  return (
    <Page colors={colors} title="Магазин коннекторов" top={TITLEBAR_HEIGHT}>
      <Card colors={colors}>
        {rows(cells).map((row, rowIndex, all) => (
          <View
            key={rowIndex}
            class="flex-row"
            style={{
              height: CELL_HEIGHT,
              borderBottomWidth: rowIndex === all.length - 1 ? 0 : 1,
              borderColor: colors.border,
            }}
          >
            {row.map((cell, cellIndex) => (
              <View
                key={cellIndex}
                class={cell ? "flex-1 flex-row items-center" : "flex-1"}
                role={cell?.kind === "connector" ? "button" : undefined}
                accessibilityLabel={cell?.kind === "connector" ? cell.connector.name : undefined}
                onPress={cell?.kind === "connector" ? () => open(cell.connector) : undefined}
                hoverStyle={cell ? { backgroundColor: colors.raised } : undefined}
                style={{
                  gap: 10,
                  paddingLeft: 14,
                  paddingRight: 14,
                  cursor: cell?.kind === "connector" ? "pointer" : undefined,
                  borderRightWidth: cellIndex === GRID_COLUMNS - 1 ? 0 : 1,
                  borderColor: colors.border,
                }}
              >
                {cell?.kind === "connector" ? (
                  <>
                    <Icon
                      name={(cell.connector.icon ?? "plug") as never}
                      size={16}
                      color={connected(props, cell.connector.id) ? colors.accent : colors.muted}
                    />
                    <Text style={{ fontSize: 13, color: colors.foreground }}>
                      {cell.connector.name}
                    </Text>
                  </>
                ) : cell?.kind === "missing" ? (
                  <>
                    <View
                      class="items-center justify-center rounded-md"
                      style={{
                        width: 24,
                        height: 24,
                        borderWidth: 1,
                        borderStyle: "dashed",
                        borderColor: colors.border,
                      }}
                    >
                      <Icon name="plus" size={12} color={colors.muted} />
                    </View>
                    <View style={{ gap: 1 }}>
                      <Text style={{ fontSize: 13, color: colors.foreground }}>
                        Чего-то не хватает?
                      </Text>
                      <Text style={{ fontSize: 11, lineHeight: 14, color: colors.muted }}>
                        Попроси агента добавить
                      </Text>
                    </View>
                  </>
                ) : null}
              </View>
            ))}
          </View>
        ))}
      </Card>
      {connectFor() ? ConnectorDialog(props) : null}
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
