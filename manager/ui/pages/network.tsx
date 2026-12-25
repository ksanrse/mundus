import { signal, Text, View } from "nsh";
import { CardRow, PillButton, StatusDot } from "../nsh-ui";
import { Card, SectionLabel } from "../page";
import type { PageProps } from "../commands";
import { Page } from "../page";
import { ConnectorStore } from "./connectors";
import type { SyncMode, SyncPolicyRule } from "../state";

/** The next mode in the cycle: full → metadata → none → full. Narrowing never
 * deletes local data; widening uses the kernel's existing backfill. */
const NEXT_MODE: Record<SyncMode, SyncMode> = {
  full: "metadata",
  metadata: "none",
  none: "full",
};

/** The mode as the page reads it. */
const MODE_LABEL: Record<SyncMode, string> = {
  full: "Полно",
  metadata: "Метаданные",
  none: "Нет",
};

/** The device whose trust revocation awaits confirmation. Registry
 * revocation (`devices.disable`) is destructive and separate from
 * `sync.disconnect`: the device loses its trust anchor, not just the live
 * connection. The confirmation lives on the page, not in App.tsx, which is
 * already at its file-size limit. */
const confirmDisable = signal("");

export function DevicesPage(props: PageProps) {
  const state = () => props.state();
  const peers = () => state().sync.peers;
  const registry = () => state().registry;
  const policy = () => state().syncPolicy;
  /** The trust status of one device, from the registry. A peer the registry
   * does not know reads as trusted: an older Engine may not answer the
   * registry call at all. */
  const trustOf = (id: string) =>
    registry().devices.find((device) => device.deviceId === id)?.enabled ?? true;
  /** Sends the policy with one rule's mode cycled. The Engine owns the
   * revision check; the page sends what it last read. */
  const cycleMode = (rule: SyncPolicyRule) => {
    const rules = policy().rules.map((existing) =>
      existing.resourceKind === rule.resourceKind && existing.resourceId === rule.resourceId
        ? { ...existing, mode: NEXT_MODE[existing.mode] }
        : existing,
    );
    props.onCommand("sync.policy.set", {
      profileId: policy().profileId,
      name: policy().name,
      active: policy().active,
      expectedRevision: policy().revision,
      rules,
    });
  };
  return (
    <Page
      colors={props.colors}
      title="Девайсы"
      hint="Другие компьютеры, подключённые к этому Mundus"
    >
      <View>
        <SectionLabel colors={props.colors}>Этот компьютер</SectionLabel>
        <Card colors={props.colors}>
          <CardRow
            colors={props.colors}
            icon="monitor"
            iconFill={props.colors.raised}
            accent={props.colors.accent}
            title={state().client.name}
            subtitle={
              state().sync.running
                ? "Текущее устройство · синхронизация включена"
                : "Текущее устройство"
            }
            right={
              <StatusDot colors={props.colors} tone={state().sync.running ? "success" : "muted"} />
            }
            last
          />
        </Card>
      </View>
      <View>
        <SectionLabel colors={props.colors}>Связанные</SectionLabel>
        <Card colors={props.colors}>
          {peers().length ? (
            peers().map((device, index, list) => {
              const trusted = trustOf(device.id);
              const confirming = confirmDisable() === device.id;
              return (
                <CardRow
                  key={device.id}
                  colors={props.colors}
                  icon="monitor"
                  iconFill={props.colors.raised}
                  title={device.name}
                  subtitle={
                    confirming
                      ? "Отозвать доверие? Устройство не сможет синхронизироваться."
                      : trusted
                        ? device.status === "online"
                          ? "Онлайн · доверено"
                          : "Не в сети · доверено"
                        : "Доверие отозвано"
                  }
                  last={index === list.length - 1}
                  right={
                    <View class="flex-row items-center gap-2">
                      <StatusDot
                        colors={props.colors}
                        tone={
                          !trusted ? "danger" : device.status === "online" ? "success" : "muted"
                        }
                      />
                      {confirming ? (
                        <>
                          <PillButton
                            colors={props.colors}
                            label="Отмена"
                            onPress={() => confirmDisable.set("")}
                          />
                          <PillButton
                            colors={props.colors}
                            tone="danger"
                            label="Да, отозвать"
                            onPress={() => {
                              confirmDisable.set("");
                              props.onCommand("device.disable", { id: device.id });
                            }}
                          />
                        </>
                      ) : trusted ? (
                        <>
                          <PillButton
                            colors={props.colors}
                            tone="danger"
                            label="Отозвать"
                            onPress={() => confirmDisable.set(device.id)}
                          />
                          <PillButton
                            colors={props.colors}
                            tone="danger"
                            label="Отключить"
                            onPress={() => props.onCommand("device.unlink", { id: device.id })}
                          />
                        </>
                      ) : null}
                    </View>
                  }
                />
              );
            })
          ) : (
            <CardRow
              colors={props.colors}
              title="Пока никого"
              subtitle="Подключите второе устройство, чтобы делиться задачами и заметками"
              last
            />
          )}
        </Card>
      </View>
      {policy().rules.length ? (
        <View>
          <SectionLabel colors={props.colors}>Что этот компьютер отправляет</SectionLabel>
          <Card colors={props.colors}>
            {policy().rules.map((rule, index, list) => (
              <CardRow
                key={`${rule.resourceKind}:${rule.resourceId}`}
                colors={props.colors}
                title={rule.resourceId}
                subtitle={`${rule.resourceKind} · ${MODE_LABEL[rule.mode] ?? rule.mode}`}
                last={index === list.length - 1}
                right={
                  <PillButton
                    colors={props.colors}
                    label={MODE_LABEL[rule.mode] ?? rule.mode}
                    onPress={() => cycleMode(rule)}
                  />
                }
              />
            ))}
          </Card>
        </View>
      ) : null}
      <View>
        <Card colors={props.colors}>
          <CardRow
            colors={props.colors}
            icon="plus"
            iconFill={props.colors.raised}
            title="Подключить устройство"
            subtitle="Введите код, который показывает другое устройство"
            last
            right={
              <PillButton
                colors={props.colors}
                tone="accent"
                label="Подключить"
                onPress={() => props.onCommand("connect.open")}
              />
            }
          />
        </Card>
      </View>
    </Page>
  );
}

/**
 * Where Mundus gets what it knows. The one source this Engine answers for is
 * the activity it records on this machine; it has no operation for an outside
 * service, so the page names no service and offers no switch that would write
 * nowhere — it says what is there and links to it.
 */
export function SourcesPage(props: PageProps) {
  return (
    <Page
      colors={props.colors}
      title="Источники"
      hint="Откуда Mundus берёт данные на этом компьютере"
      footer={
        <View
          onPress={() => props.onCommand("route", { route: "connectors" })}
          role="button"
          accessibilityLabel="Перейти в магазин коннекторов"
          hoverStyle={{ opacity: 0.9 }}
          class="items-center justify-center rounded-[10px]"
          style={{
            paddingTop: 10,
            paddingBottom: 10,
            backgroundColor: props.colors.accent,
            cursor: "pointer",
          }}
        >
          <Text
            style={{
              fontSize: 14,
              lineHeight: 16,
              fontWeight: "500",
              color: props.colors.accentText,
            }}
          >
            Перейти в магазин коннекторов
          </Text>
        </View>
      }
    >
      <View>
        <SectionLabel colors={props.colors}>На этом компьютере</SectionLabel>
        <Card colors={props.colors}>
          <CardRow
            colors={props.colors}
            icon="pulse"
            iconFill={props.colors.raised}
            accent={props.colors.accent}
            title="Активность"
            subtitle="Время работы в приложениях"
            last
            right={
              <PillButton
                colors={props.colors}
                label="Открыть"
                onPress={() => props.onCommand("route", { route: "activity" })}
              />
            }
          />
        </Card>
      </View>
      {ConnectorStore(props)}
    </Page>
  );
}
