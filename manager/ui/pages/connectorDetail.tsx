import { Clipboard, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import type { PageProps } from "@/commands";
import { Button, SettingsRow, SettingsSection, mixHex } from "@/kit";
import { Icon } from "@/nsh-ui";
import { STORE_GUTTER } from "@/chrome";
import { Page } from "@/page";
import { ServiceLogo } from "@/serviceLogo";
import type { Connector } from "@/pages/connectors";
import { ConnectorOAuthPage, resetOAuthSectionState } from "@/pages/connectorOAuth";

export const keyDraft = signal("");
export const checkNonce = signal(0);
export const checkSaved = signal(false);
export const keyEditing = signal(false);
export const checking = signal(false);
export const checkAnswer = signal<{ id: string; ok: boolean; nonce: number } | null>(null);
const copiedCmd = signal(false);
let copiedTimer: ReturnType<typeof setTimeout> | undefined;

/** Resets transient form state when navigating to a connector's detail page. */
export function resetConnectorDetailState() {
  keyDraft.set("");
  checkNonce.set(0);
  checkSaved.set(false);
  keyEditing.set(false);
  checking.set(false);
  checkAnswer.set(null);
  copiedCmd.set(false);
  resetOAuthSectionState();
}

function copyCommand(cmd: string) {
  void Clipboard.writeText(cmd);
  copiedCmd.set(true);
  clearTimeout(copiedTimer);
  copiedTimer = setTimeout(() => copiedCmd.set(false), 1500);
}

/**
 * Full-page settings view for one connector inside the Connector Store window
 * (replaces the old modal dialog and uses the standard `Button` kit).
 */
export function ConnectorDetailPage(props: PageProps & { connector: Connector }) {
  const colors = props.colors;
  const connector = props.connector;
  const isConnected = () => props.state().connectors?.[connector.id]?.connected === true;
  const oauth = connector.connection.find((way) => way.type === "oauth");
  if (oauth) {
    return (
      <ConnectorOAuthPage
        colors={colors}
        state={props.state}
        onCommand={props.onCommand}
        connector={connector}
        oauth={oauth}
      />
    );
  }
  const api = connector.connection.find((way) => way.type === "api");
  const offlineWays = connector.connection.filter(
    (way) => way.type !== "api" && way.type !== "oauth",
  );

  const verify = () => {
    const key = keyDraft().trim();
    if (!key) return;
    checking.set(true);
    const nonce = Date.now();
    checkNonce.set(nonce);
    props.onCommand("connector.auth.check", { id: connector.id, key, nonce });
  };

  const save = () => {
    const key = keyDraft().trim();
    if (!key) return;
    props.onCommand("connector.auth", { id: connector.id, key });
    checkSaved.set(true);
    keyEditing.set(false);
  };

  const answer = () => checkAnswer();
  const isMyAnswer = () => {
    const a = answer();
    return a !== null && a.id === connector.id && a.nonce === checkNonce();
  };
  const busy = () => checking() && !isMyAnswer();
  const verified = () => isMyAnswer() && answer()?.ok === true;
  const failed = () => isMyAnswer() && answer()?.ok === false;

  return (
    <Page colors={colors} top={10} gutter={STORE_GUTTER}>
      {/* Service header card */}
      <SettingsSection colors={colors}>
        <SettingsRow
          colors={colors}
          first
          leading={
            <View
              class="items-center justify-center shrink-0"
              style={{
                width: 40,
                height: 40,
                borderRadius: 10,
                backgroundColor: mixHex(colors.card, colors.foreground, 0.08),
              }}
            >
              <ServiceLogo
                path={connector.logo}
                fallback={connector.icon ?? "plug"}
                fallbackColor={isConnected() ? colors.accent : colors.muted}
                size={24}
                radius={6}
              />
            </View>
          }
          title={connector.name}
          description={connector.description}
        >
          <View class="shrink-0 flex-row items-center" style={{ gap: 8 }}>
            {isConnected() ? (
              <View
                class="shrink-0 items-center justify-center rounded-full"
                style={{
                  paddingHorizontal: 10,
                  paddingVertical: 4,
                  backgroundColor: mixHex(colors.card, colors.success, 0.2),
                }}
              >
                <Text style={{ fontSize: 12, fontWeight: 600, color: colors.success }}>
                  Подключено
                </Text>
              </View>
            ) : null}
            {connector.homepage ? (
              <Button
                compact
                className="shrink-0"
                colors={colors}
                label="Сайт"
                onPress={() => props.onCommand("link.open", { url: connector.homepage })}
              />
            ) : null}
          </View>
        </SettingsRow>
      </SettingsSection>

      {/* API key connection */}
      {api ? (
        <SettingsSection colors={colors} title={api.label || "Подключение по API"}>
          <View style={{ paddingHorizontal: 16, paddingTop: 14, paddingBottom: 14, gap: 10 }}>
            {api.hint ? (
              <Text style={{ fontSize: 12.5, lineHeight: 18, color: colors.muted }}>
                {api.hint}
              </Text>
            ) : null}

            {isConnected() && !keyEditing() ? (
              <View class="flex-row items-center" style={{ gap: 10 }}>
                <View
                  class="h-8 flex-1 flex-row items-center rounded-[10px] px-3"
                  style={{ backgroundColor: colors.input ?? colors.raised }}
                >
                  <Text style={{ fontSize: 13, letterSpacing: 3, color: colors.muted }}>
                    ••••••••
                  </Text>
                </View>
                <Button
                  compact
                  colors={colors}
                  label="Изменить ключ"
                  onPress={() => {
                    keyDraft.set("");
                    checkSaved.set(false);
                    keyEditing.set(true);
                  }}
                />
              </View>
            ) : (
              <View style={{ gap: 10 }}>
                <Input
                  value={keyDraft()}
                  onChange={(event: { value?: string } | string) => {
                    const next = typeof event === "string" ? event : (event.value ?? "");
                    keyDraft.set(next);
                    checkSaved.set(false);
                  }}
                  placeholder={api.keyEnv ?? "API key"}
                  masked
                  accessibilityLabel="API-ключ"
                  class="h-8 rounded-[10px] px-3 text-[13px]"
                  style={{
                    backgroundColor: colors.input ?? colors.raised,
                    color: colors.foreground,
                  }}
                />
                <View class="flex-row items-center justify-end" style={{ gap: 8 }}>
                  {api.keyHelp ? (
                    <Button
                      compact
                      colors={colors}
                      label="Где взять API-ключ"
                      onPress={() => props.onCommand("link.open", { url: api.keyHelp })}
                    />
                  ) : null}
                  {keyEditing() && isConnected() ? (
                    <Button
                      compact
                      colors={colors}
                      label="Отмена"
                      onPress={() => {
                        keyDraft.set("");
                        keyEditing.set(false);
                      }}
                    />
                  ) : null}
                  {verified() ? (
                    <Button
                      compact
                      selected
                      colors={colors}
                      label="Сохранить ключ"
                      style={{ backgroundColor: colors.success }}
                      textColor={colors.background}
                      onPress={save}
                    />
                  ) : (
                    <Button
                      compact
                      selected
                      colors={colors}
                      label={busy() ? "Проверка…" : "Проверить"}
                      disabled={busy() || !keyDraft().trim()}
                      onPress={verify}
                    />
                  )}
                </View>
              </View>
            )}

            {checkSaved() ? (
              <Text style={{ fontSize: 12, lineHeight: 18, color: colors.success }}>
                Ключ сохранён — {connector.name} подключён.
              </Text>
            ) : failed() ? (
              <Text style={{ fontSize: 12, lineHeight: 18, color: colors.danger }}>
                Ключ не подошёл — проверьте его на странице сервиса.
              </Text>
            ) : !isConnected() && !keyDraft().trim() ? (
              <Text style={{ fontSize: 12, lineHeight: 18, color: colors.muted }}>
                Введите API-ключ — без него живая проверка невозможна.
              </Text>
            ) : null}
          </View>
        </SettingsSection>
      ) : null}

      {/* Offline / file export connection ways */}
      {offlineWays.map((way, idx) => (
        <SettingsSection key={`${way.type}-${idx}`} colors={colors} title={way.label}>
          <View style={{ paddingHorizontal: 16, paddingTop: 14, paddingBottom: 14, gap: 10 }}>
            {way.hint ? (
              <Text style={{ fontSize: 12.5, lineHeight: 18, color: colors.muted }}>
                {way.hint}
              </Text>
            ) : null}
            {way.run ? (
              <View class="flex-row items-center" style={{ gap: 10 }}>
                <View
                  class="min-w-0 flex-1 rounded-[8px] px-3 py-2"
                  style={{ backgroundColor: colors.input ?? colors.raised }}
                >
                  <Text class="font-mono" style={{ fontSize: 11.5, color: colors.foreground }}>
                    {way.run}
                  </Text>
                </View>
                <Button
                  compact
                  colors={colors}
                  label={copiedCmd() ? "Скопировано" : "Скопировать"}
                  onPress={() => copyCommand(way.run!)}
                />
              </View>
            ) : null}
          </View>
        </SettingsSection>
      ))}

      {!oauth && !api && offlineWays.length === 0 ? (
        <SettingsSection colors={colors}>
          <View class="flex-row items-center" style={{ padding: 16, gap: 10 }}>
            <Icon name="plug" size={16} color={colors.muted} />
            <Text style={{ fontSize: 13, color: colors.muted }}>
              Для этого сервиса пока нет настраиваемых способов подключения.
            </Text>
          </View>
        </SettingsSection>
      ) : null}
    </Page>
  );
}
