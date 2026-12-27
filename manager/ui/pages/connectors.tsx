import { Image, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import type { ImageAsset } from "nsh";
import { SettingsSection, rowDivider } from "@/kit";
import { Icon, PillButton } from "@/nsh-ui";
import { Card, CardRow, Page, SectionLabel } from "@/page";
import { ConnectorSearchBar, EmptyExternalServicesCard } from "@/serviceBadges";
import { Modal, note } from "@/modal";
import type { PageProps } from "@/commands";
import { TITLEBAR_HEIGHT } from "@/chrome";
import { CONNECTOR_LOGOS } from "@/assets/connectors";
import registry from "@connectors/registry.json";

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
  /** Where the service hands out its API key, opened by the dialog's link. */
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

/** Search query filtering the connector store grid. */
export const storeSearch = signal("");

/** The connector whose connect dialog is open, and the key being typed. */
export const connectFor = signal<string | null>(null);
export const keyDraft = signal("");
/** The nonce of the «Проверить» press the current answer belongs to, so a slow
 * answer to an old key is never read as the key being typed now. */
export const checkNonce = signal(0);
/** Set once «Сохранить ключ» went out: the dialog then only says it worked. */
export const checkSaved = signal(false);
/** Whether the key field is editable: a stored key shows masked and read-only
 * until the pencil beside it asks for a change. */
export const keyEditing = signal(false);
/** A «Проверить» press is in flight. */
export const checking = signal(false);
/** The Engine's answer to the last «Проверить», written by the App's state
 * handler: a signal of its own, because a child component's body does not
 * re-run on a state read through its props. */
export const checkAnswer = signal<{ id: string; ok: boolean; nonce: number } | null>(null);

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
                onPress={() => openConnector(connector.id)}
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

/** The bundled mark of `connector`, when the registry names one. */
function LOGO_OF(connector: Connector): ImageAsset | undefined {
  return connector.logo ? CONNECTOR_LOGOS[connector.logo] : undefined;
}

/** An arrow glyph of the store's own: the kit has no arrows, only chevrons. */
const ARROW_DOWN =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M12%204v14M6%2012l6%206%206-6%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";
const ARROW_UP =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M12%2020V6M6%2012l6-6%206%206%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";
/** The pencil that unlocks the stored key's field. */
const PENCIL =
  "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%3E%3Cpath%20d%3D%22M4%2020l1.2-4.2L16.5%204.5a2.1%202.1%200%200%201%203%203L8.2%2018.8 4%2020z%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%2F%3E%3C%2Fsvg%3E";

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

/** The store page: search bar at the top plus the connectors as a grid of tiles.
 * The sidebar is slid away on this route (`App.tsx`), and the page starts below
 * the window's own chrome. */
export function ConnectorStorePage(props: PageProps) {
  const colors = props.colors;
  const open = (connector: Connector) => openConnector(connector.id);
  const filtered = () => {
    const q = storeSearch().trim().toLowerCase();
    if (!q) return CONNECTORS;
    return CONNECTORS.filter(
      (c) => c.name.toLowerCase().includes(q) || c.description.toLowerCase().includes(q),
    );
  };
  return (
    <Page colors={colors} title="Магазин коннекторов" top={12}>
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
                    onPress={() => open(connector)}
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

/** Opens the connect dialog for `id` with a clean slate. */
export function openConnector(id: string) {
  keyDraft.set("");
  checkNonce.set(0);
  checkSaved.set(false);
  keyEditing.set(false);
  checking.set(false);
  checkAnswer.set(null);
  connectFor.set(id);
}

/** A dialog footer button, squared off on the left's request: «Отмена» wears
 * no radius. No hover while disabled — a disabled button that still answers
 * the pointer reads as pressable. */
function dialogButton(
  colors: PageProps["colors"],
  label: string,
  onPress: () => void,
  opts: { accent?: boolean; success?: boolean; disabled?: boolean; icon?: any } = {},
) {
  const disabled = opts.disabled ?? false;
  const background = opts.success ? colors.success : opts.accent ? colors.accent : colors.raised;
  const ink =
    opts.success || opts.accent
      ? opts.success
        ? colors.background
        : colors.accentText
      : colors.foreground;
  return (
    <View
      onPress={disabled ? undefined : onPress}
      role="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled }}
      hoverStyle={disabled ? undefined : { opacity: 0.9 }}
      class="flex-row items-center justify-center rounded-md"
      style={{
        gap: 6,
        paddingLeft: 12,
        paddingRight: 12,
        paddingTop: 7,
        paddingBottom: 7,
        backgroundColor: background,
        opacity: disabled ? 0.5 : 1,
        cursor: disabled ? "default" : "pointer",
      }}
    >
      {opts.icon ?? null}
      <Text
        style={{
          fontSize: 13,
          lineHeight: 15,
          fontWeight: "500",
          color: ink,
        }}
      >
        {label}
      </Text>
    </View>
  );
}

/** The connect dialog for one connector, called from the App's root while
 * `connectFor` names it: the connection type decides the body — an API key
 * field for an api type, the command for a file/offline one. */
/** The dialog's right-hand button: «Проверить» — with a spinner while the
 * Engine is asking the service — until its answer for the nonce just sent
 * says the key is valid, then a green «Сохранить ключ». The reads stand in the
 * returned JSX, where nsh tracks them. */
function verifyAction(props: {
  colors: PageProps["colors"];
  connector: Connector;
  onVerify: () => void;
  onSave: () => void;
}) {
  const answer = checkAnswer();
  const mine = answer !== null && answer.id === props.connector.id && answer.nonce === checkNonce();
  const busy = checking() && !mine;
  const verified = mine && answer!.ok === true;
  if (verified) {
    return dialogButton(props.colors, "Сохранить ключ", props.onSave, { success: true });
  }
  return dialogButton(props.colors, busy ? "Проверка…" : "Проверить", props.onVerify, {
    accent: true,
    disabled: busy || !keyDraft().trim(),
    icon: busy ? (
      <View style={{ animationName: "spin" }}>
        <Icon name="refresh" size={13} color={props.colors.accentText} />
      </View>
    ) : null,
  });
}

export function ConnectorDialog(props: PageProps) {
  const colors = props.colors;
  const connector = CONNECTORS.find((entry) => entry.id === connectFor());
  if (!connector) return null;
  const api = connector.connection.find((way) => way.type === "api");
  const other = connector.connection.find((way) => way.type !== "api");
  const close = () => connectFor.set(null);
  const verify = () => {
    const key = keyDraft().trim();
    if (!key) return;
    checking.set(true);
    checkNonce.set(Date.now());
    props.onCommand("connector.auth.check", { id: connector.id, key, nonce: checkNonce() });
  };
  const save = () => {
    const key = keyDraft().trim();
    if (!key) return;
    props.onCommand("connector.auth", { id: connector.id, key });
    checkSaved.set(true);
  };
  return (
    <Modal
      title={`Подключить ${connector.name}`}
      titleRight={
        api?.keyHelp ? (
          <View
            role="button"
            accessibilityLabel="Где взять API-ключ"
            onPress={() => props.onCommand("link.open", { url: api.keyHelp })}
            class="items-center justify-center rounded-md"
            hoverStyle={{ backgroundColor: colors.raised }}
            style={{ width: 24, height: 24, cursor: "pointer" }}
          >
            <Icon name="external" size={14} color={colors.muted} />
          </View>
        ) : null
      }
      colors={colors}
      onDismiss={close}
      footer={
        <>
          <View class="flex-1" />
          {api ? (
            checkSaved() ? (
              dialogButton(colors, "Готово", close)
            ) : (
              <>
                {dialogButton(colors, "Отмена", close)}
                {verifyAction({ colors, connector, onVerify: verify, onSave: save })}
              </>
            )
          ) : (
            dialogButton(colors, "Готово", close)
          )}
        </>
      }
    >
      {api ? (
        <View style={{ gap: 8 }}>
          {connected(props, connector.id) && !keyEditing() ? (
            /* A stored key: masked and read-only, with the pencil to change it. */
            <View
              class="h-8 flex-1 flex-row items-center rounded-[10px] px-2.5"
              style={{ backgroundColor: colors.input ?? colors.raised }}
            >
              <Text style={{ fontSize: 13, letterSpacing: 3, color: colors.muted }}>••••••••</Text>
              <View class="flex-1" />
              <View
                role="button"
                accessibilityLabel="Изменить ключ"
                onPress={() => {
                  keyDraft.set("");
                  keyEditing.set(true);
                }}
                class="items-center justify-center rounded-md"
                hoverStyle={{ backgroundColor: colors.raised }}
                style={{ width: 24, height: 24, cursor: "pointer" }}
              >
                <Image src={PENCIL} style={{ width: 13, height: 13, tintColor: colors.muted }} />
              </View>
            </View>
          ) : (
            <Input
              value={keyDraft()}
              onChange={(event: { value?: string } | string) =>
                keyDraft.set(typeof event === "string" ? event : (event.value ?? ""))
              }
              placeholder={api.keyEnv ?? "API key"}
              masked
              accessibilityLabel="API-ключ"
              class="h-8 rounded-[10px] px-2.5 text-[13px]"
              style={{
                backgroundColor: colors.input ?? colors.raised,
                color: colors.foreground,
              }}
            />
          )}
          {checkSaved() ? (
            <Text class="text-[12px] leading-[18px]" style={{ color: colors.success }}>
              Ключ сохранён — {connector.name} подключён.
            </Text>
          ) : checkAnswer() !== null &&
            checkAnswer()!.id === connector.id &&
            checkAnswer()!.nonce === checkNonce() &&
            checkAnswer()!.ok === false ? (
            <Text class="text-[12px] leading-[18px]" style={{ color: colors.danger }}>
              Ключ не подошёл — проверь его на странице сервиса.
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
