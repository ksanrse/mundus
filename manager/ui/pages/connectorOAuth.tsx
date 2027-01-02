import { signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { appIconFromStored } from "@/appIconPicker";
import type { PageProps } from "@/commands";
import { STORE_GUTTER } from "@/chrome";
import { pickConnectorFile } from "@/connectorFiles";
import { Button, SettingsRow, mixHex } from "@/kit";
import { Page } from "@/page";
import { ServiceLogo } from "@/serviceLogo";
import type { Connector, ConnectorConnection } from "@/pages/connectors";
import { ConnectorOAuthRun } from "@/pages/connectorOAuthRun";
import {
  ConnectHero,
  createOrbitController,
  type ConnectHeroBadge,
} from "@/pages/obsidianImport/connectHero";

const SELECTED_GREEN = "#1f9d55";

const callbackDraft = signal("");
const manualOpen = signal(false);
const dragOver = signal(false);
const pickError = signal("");

export function resetOAuthSectionState() {
  callbackDraft.set("");
  manualOpen.set(false);
  dragOver.set(false);
  pickError.set("");
}

function fileUriToPath(uri: string): string {
  if (!uri.startsWith("file://")) return uri;
  const raw = uri.replace(/^file:\/\//, "");
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

function badgeFor(connector: Connector): ConnectHeroBadge {
  return {
    logoPath: connector.logo,
    fallback: connector.icon ?? "pulse",
    fallbackColor: "#f97316",
    tileBg: "#2a160c",
    logoSize: 28,
  };
}

/**
 * Full-page OAuth connector shell reusing Obsidian's visual components:
 * `ConnectHero` orbital animation, `StepVault`-style account and JSON
 * dropzone cards, sticky footer actions, and `StepRun`-style progress/report.
 */
export function ConnectorOAuthPage(
  props: PageProps & { connector: Connector; oauth: ConnectorConnection },
) {
  const colors = props.colors;
  const connector = props.connector;
  const badge = badgeFor(connector);
  const idleOrbit = createOrbitController();
  const tileBg = mixHex(colors.card, colors.foreground, 0.07);

  const entry = () => props.state().connectors?.[connector.id];
  const isConnected = () => entry()?.connected === true;
  const oauthState = () => {
    const cur = props.state().connectors?.oauth;
    return cur?.id === connector.id ? cur : undefined;
  };
  const syncState = () => {
    const cur = props.state().connectors?.oauthSync;
    return cur?.id === connector.id ? cur : undefined;
  };
  const loginStatus = () => oauthState()?.status ?? "idle";
  const loginBusy = () => loginStatus() === "loading" || loginStatus() === "exchanging";
  const syncStatus = () => syncState()?.status ?? "idle";
  const inRunView = () =>
    syncStatus() === "running" || syncStatus() === "done" || syncStatus() === "error";
  const showManual = () =>
    !isConnected() && (manualOpen() || loginStatus() === "awaiting_callback");
  const hasFooter = () => syncStatus() !== "running";

  const heroMode = () => {
    if (loginBusy()) return "busy" as const;
    if (loginStatus() === "error") return "error" as const;
    return "idle" as const;
  };

  const heroSubtitle = () => {
    if (loginStatus() === "exchanging") {
      return "Обмениваем код авторизации и определяем регион аккаунта…";
    }
    if (loginStatus() === "loading") {
      return "Ожидаем завершение входа в окне Huawei ID…";
    }
    if (loginStatus() === "cancelled") return "Вход отменён";
    if (loginStatus() === "error" && oauthState()?.error) return oauthState()!.error!;
    if (isConnected()) {
      return entry()?.dataOrigin
        ? `Аккаунт подключён · ${entry()!.dataOrigin}`
        : "Аккаунт подключён";
    }
    return connector.description;
  };

  const accountDescription = () => {
    if (isConnected()) {
      return entry()?.dataOrigin
        ? `Подключён · ${entry()!.dataOrigin}`
        : "Токены сохранены в Engine";
    }
    return props.oauth.hint || "Вход в аккаунт через OAuth. Токены хранятся локально в Engine.";
  };

  const pickJsonFile = async () => {
    try {
      pickError.set("");
      const picked = await pickConnectorFile(connector.id);
      if (!picked) return;
      props.onCommand("connector.oauth.importFile", {
        id: connector.id,
        fileName: picked.name,
        text: picked.text,
      });
    } catch (cause) {
      pickError.set(cause instanceof Error ? cause.message : String(cause));
    }
  };

  const pillFill = () =>
    isConnected() ? SELECTED_GREEN : mixHex(colors.card, colors.foreground, 0.08);
  const pillHover = () =>
    isConnected()
      ? { opacity: 0.9 }
      : { backgroundColor: mixHex(colors.card, colors.foreground, 0.14) };

  return (
    <View testID="connector-oauth-page" class="min-h-0 flex-1 flex-col">
      <View class="min-h-0 flex-1 flex-col" style={{ overflow: "hidden" }}>
        {inRunView() ? (
          <ConnectorOAuthRun
            colors={colors}
            appIcon={() => appIconFromStored(props.state().settings.appIcon)}
            badge={badge}
            syncState={syncState}
          />
        ) : (
          <Page colors={colors} top={10} gutter={STORE_GUTTER}>
            <View class="flex-col" style={{ gap: 12 }}>
              <ConnectHero
                colors={colors}
                appIcon={() => appIconFromStored(props.state().settings.appIcon)}
                badge={badge}
                testID="huawei-connect-hero"
                mode={heroMode}
                subtitle={heroSubtitle}
                controller={idleOrbit}
              />

              {/* Account connection card (Obsidian VaultRow pattern) */}
              <View class="rounded-xl overflow-hidden" style={{ backgroundColor: colors.card }}>
                <SettingsRow
                  colors={colors}
                  first
                  leading={
                    <View
                      class="items-center justify-center shrink-0"
                      style={{
                        width: 34,
                        height: 34,
                        borderRadius: 9,
                        backgroundColor: tileBg,
                      }}
                    >
                      <ServiceLogo
                        path={connector.logo}
                        fallback={connector.icon ?? "pulse"}
                        fallbackColor="#f97316"
                        size={20}
                        radius={5}
                      />
                    </View>
                  }
                  title={props.oauth.label || connector.name}
                  description={accountDescription()}
                >
                  {isConnected() ? (
                    <View
                      class="shrink-0 items-center justify-center rounded-full"
                      style={{
                        height: 28,
                        paddingHorizontal: 13,
                        backgroundColor: pillFill(),
                      }}
                    >
                      <Text
                        style={{
                          fontSize: 13,
                          lineHeight: 16,
                          fontWeight: "500",
                          color: "#ffffff",
                        }}
                      >
                        Подключён
                      </Text>
                    </View>
                  ) : (
                    <View
                      role="button"
                      accessibilityState={{ disabled: loginBusy() }}
                      onPress={
                        loginBusy()
                          ? undefined
                          : () => props.onCommand("connector.oauth.login", { id: connector.id })
                      }
                      hoverStyle={loginBusy() ? undefined : pillHover()}
                      class="shrink-0 items-center justify-center rounded-full"
                      style={{
                        height: 28,
                        paddingHorizontal: 13,
                        backgroundColor: pillFill(),
                        cursor: loginBusy() ? "default" : "pointer",
                        opacity: loginBusy() ? 0.5 : 1,
                      }}
                    >
                      <Text
                        style={{
                          fontSize: 13,
                          lineHeight: 16,
                          fontWeight: "500",
                          color: colors.foreground,
                        }}
                      >
                        {loginBusy() ? "Ожидаем вход…" : "Войти"}
                      </Text>
                    </View>
                  )}
                </SettingsRow>

                {showManual() ? (
                  <View
                    style={{
                      paddingHorizontal: 16,
                      paddingTop: 10,
                      paddingBottom: 14,
                      gap: 8,
                    }}
                  >
                    <Text style={{ fontSize: 12, lineHeight: 17, color: colors.muted }}>
                      Если вход прошёл во внешнем браузере, вставьте итоговый адрес
                      hms://redirect_url?…
                    </Text>
                    <View class="flex-row items-center" style={{ gap: 8 }}>
                      <Input
                        value={callbackDraft()}
                        onChange={(event: { value?: string } | string) =>
                          callbackDraft.set(typeof event === "string" ? event : (event.value ?? ""))
                        }
                        placeholder="hms://redirect_url?state=…&code=…"
                        accessibilityLabel="Callback URL"
                        class="h-8 flex-1 rounded-[10px] px-3 text-[13px]"
                        style={{
                          backgroundColor: colors.input ?? colors.raised,
                          color: colors.foreground,
                        }}
                      />
                      <Button
                        compact
                        selected
                        colors={colors}
                        label="Подтвердить"
                        disabled={loginBusy() || !callbackDraft().trim()}
                        onPress={() =>
                          props.onCommand("connector.oauth.complete", {
                            id: connector.id,
                            callbackUrl: callbackDraft().trim(),
                          })
                        }
                      />
                    </View>
                  </View>
                ) : null}
              </View>

              {/* JSON export file dropzone / picker card (Obsidian StepVault pattern) */}
              <View class="rounded-xl overflow-hidden" style={{ backgroundColor: colors.card }}>
                <View
                  testID="oauth-file-dropzone"
                  role="button"
                  accessibilityLabel="Выбрать JSON-файл"
                  onPress={() => {
                    void pickJsonFile();
                  }}
                  onFileDragEnter={() => dragOver.set(true)}
                  onFileDragLeave={() => dragOver.set(false)}
                  onFileDrop={(e) => {
                    dragOver.set(false);
                    const first = e.uris[0];
                    if (!first) return;
                    pickError.set("");
                    props.onCommand("connector.oauth.importFile", {
                      id: connector.id,
                      filePath: fileUriToPath(first),
                    });
                  }}
                  hoverStyle={{ backgroundColor: colors.raised }}
                  class="flex-col items-center justify-center"
                  style={{
                    paddingTop: 24,
                    paddingBottom: 24,
                    paddingLeft: 16,
                    paddingRight: 16,
                    backgroundColor: dragOver() ? colors.raised : colors.card,
                    cursor: "pointer",
                    gap: 10,
                  }}
                >
                  <View
                    class="items-center justify-center"
                    style={{
                      width: 48,
                      height: 48,
                      borderRadius: 12,
                      backgroundColor: tileBg,
                    }}
                  >
                    <ServiceLogo
                      path={connector.logo}
                      fallback={connector.icon ?? "pulse"}
                      fallbackColor="#f97316"
                      size={28}
                      radius={6}
                    />
                  </View>
                  <Text
                    style={{
                      fontSize: 13.5,
                      lineHeight: 18,
                      fontWeight: "500",
                      color: colors.foreground,
                    }}
                  >
                    {dragOver() ? "Отпустите JSON-файл" : "Выбрать JSON-файл"}
                  </Text>
                  <Text
                    style={{
                      fontSize: 12,
                      lineHeight: 16,
                      textAlign: "center",
                      maxWidth: 460,
                      color: pickError() ? colors.danger : colors.muted,
                    }}
                  >
                    {pickError() ||
                      "Нажмите или перетащите motion path detail data.json из выгрузки Huawei Health"}
                  </Text>
                </View>
              </View>
            </View>
          </Page>
        )}
      </View>

      {hasFooter() ? (
        <View
          class="flex-row items-center justify-between"
          style={{
            flexShrink: 0,
            paddingTop: 12,
            paddingBottom: 16,
            paddingLeft: STORE_GUTTER,
            paddingRight: STORE_GUTTER,
          }}
        >
          <View class="flex-row items-center" style={{ gap: 8 }}>
            {inRunView() ? (
              <Button
                compact
                colors={colors}
                label="Назад"
                onPress={() => props.onCommand("connector.oauth.syncReset", { id: connector.id })}
              />
            ) : isConnected() ? (
              <>
                <Button
                  compact
                  colors={colors}
                  label="Войти заново"
                  disabled={loginBusy()}
                  onPress={() => props.onCommand("connector.oauth.login", { id: connector.id })}
                />
                <Button
                  compact
                  colors={colors}
                  label="Отключить"
                  disabled={loginBusy()}
                  onPress={() =>
                    props.onCommand("connector.oauth.disconnect", { id: connector.id })
                  }
                />
              </>
            ) : (
              <>
                <Button
                  compact
                  colors={colors}
                  label={showManual() ? "Скрыть callback" : "Вставить callback URL вручную"}
                  onPress={() => manualOpen.set(!manualOpen())}
                />
                {connector.homepage ? (
                  <Button
                    compact
                    colors={colors}
                    label="Сайт"
                    onPress={() => props.onCommand("link.open", { url: connector.homepage })}
                  />
                ) : null}
              </>
            )}
          </View>

          <View class="flex-row items-center" style={{ gap: 8, minHeight: 28 }}>
            {inRunView() ? (
              isConnected() && syncState()?.mode !== "file" ? (
                <Button
                  compact
                  selected
                  colors={colors}
                  label={syncStatus() === "error" ? "Повторить" : "Синхронизировать ещё"}
                  onPress={() => props.onCommand("connector.oauth.sync", { id: connector.id })}
                />
              ) : null
            ) : isConnected() ? (
              <Button
                compact
                selected
                colors={colors}
                label="Синхронизировать данные"
                disabled={loginBusy()}
                onPress={() => props.onCommand("connector.oauth.sync", { id: connector.id })}
              />
            ) : (
              <Button
                compact
                selected
                colors={colors}
                label={loginBusy() ? "Ожидаем вход…" : "Войти в аккаунт"}
                disabled={loginBusy()}
                onPress={() => props.onCommand("connector.oauth.login", { id: connector.id })}
              />
            )}
          </View>
        </View>
      ) : null}
    </View>
  );
}
