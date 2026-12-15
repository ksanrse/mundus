import { signal, Text, View } from "nsh";
import { CardRow, PillButton, TextInput } from "../nsh-ui";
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

/** The store page: every connector of the registry, with what it is and the
 * ways to connect it. The sidebar is slid away on this route (App.tsx). */
export function ConnectorStorePage(props: PageProps) {
  const colors = props.colors;
  return (
    <Page
      colors={colors}
      title="Магазин коннекторов"
      hint="Внешние сервисы, которые Mundus умеет подключать"
      top={TITLEBAR_HEIGHT}
    >
      <View>
        <SectionLabel colors={colors}>Все коннекторы</SectionLabel>
        <Card colors={colors}>
          {CONNECTORS.map((connector, index) => (
            <CardRow
              key={connector.id}
              colors={colors}
              icon={(connector.icon ?? "plug") as never}
              iconFill={colors.raised}
              accent={connected(props, connector.id) ? colors.accent : colors.muted}
              title={connector.name}
              subtitle={connector.description}
              last={index === CONNECTORS.length - 1}
              right={
                <View class="flex-row items-center" style={{ gap: 8 }}>
                  {connector.connection.map((way) => (
                    <Text
                      key={way.type}
                      class="rounded-full border px-2"
                      style={{
                        fontSize: 11,
                        lineHeight: 18,
                        color: colors.muted,
                        borderColor: colors.border,
                      }}
                    >
                      {way.label}
                    </Text>
                  ))}
                  <PillButton
                    colors={colors}
                    tone={connected(props, connector.id) ? "neutral" : "accent"}
                    label={connected(props, connector.id) ? "Подключено" : "Подключить"}
                    onPress={() => {
                      keyDraft.set("");
                      connectFor.set(connector.id);
                    }}
                  />
                </View>
              }
            />
          ))}
        </Card>
      </View>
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
