import { signal, Text, View } from "nsh";
import { CardRow, PillButton, StatusDot, TextInput } from "../nsh-ui";
import { Card, SectionLabel } from "../page";
import type { CommandArgs, PageProps } from "../commands";
import { Page } from "../page";
import { ConnectorStore } from "./connectors";
import { NodesSections } from "./nodes";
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

/** The resource kinds the kernel accepts for sync policy rules. */
const RESOURCE_KINDS = [
  { id: "type", label: "Тип" },
  { id: "dataset", label: "Набор" },
  { id: "blob", label: "Блоб" },
] as const;

/** The device whose trust revocation awaits confirmation. Registry
 * revocation (`devices.disable`) is destructive and separate from
 * `sync.disconnect`: the device loses its trust anchor, not just the live
 * connection. The confirmation lives on the page, not in App.tsx, which is
 * already at its file-size limit. */
const confirmDisable = signal("");

/** The add-rule form state. The form doubles as profile creation: submitting
 * the first rule against a null profile creates it. */
const addingRule = signal(false);
const newRuleKind = signal<string>("type");
const newRuleId = signal("");
const newRuleMode = signal<SyncMode>("full");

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
  /** Builds the sync.policy.set args. `expectedRevision` is sent only when
   * updating an existing profile — the kernel treats `Some(0)` as a stale
   * expectation for a first save, so a null profile sends none. */
  const buildPolicyArgs = (rules: SyncPolicyRule[]): CommandArgs => {
    const p = policy();
    const args: CommandArgs = {
      profileId: p.profileId || "local-profile",
      name: p.name || state().client.name || "Это устройство",
      active: true,
      rules,
    };
    if (p.profileId) {
      args.expectedRevision = p.revision;
    }
    return args;
  };
  /** Sends the policy with one rule's mode cycled. The Engine owns the
   * revision check; the page sends what it last read. */
  const cycleMode = (rule: SyncPolicyRule) => {
    const rules = policy().rules.map((existing) =>
      existing.resourceKind === rule.resourceKind && existing.resourceId === rule.resourceId
        ? { ...existing, mode: NEXT_MODE[existing.mode] }
        : existing,
    );
    props.onCommand("sync.policy.set", buildPolicyArgs(rules));
  };
  /** Removes one rule from the policy. */
  const removeRule = (rule: SyncPolicyRule) => {
    const rules = policy().rules.filter(
      (existing) =>
        !(existing.resourceKind === rule.resourceKind && existing.resourceId === rule.resourceId),
    );
    props.onCommand("sync.policy.set", buildPolicyArgs(rules));
  };
  /** Adds the rule from the form, creating the profile on first use. A rule
   * with the same kind and ID replaces the existing one. */
  const addRule = () => {
    const id = newRuleId().trim();
    if (!id) return;
    const rule: SyncPolicyRule = {
      resourceKind: newRuleKind(),
      resourceId: id,
      mode: newRuleMode(),
      filter: {},
    };
    const rules = [
      ...policy().rules.filter(
        (existing) =>
          !(existing.resourceKind === rule.resourceKind && existing.resourceId === rule.resourceId),
      ),
      rule,
    ];
    addingRule.set(false);
    newRuleId.set("");
    props.onCommand("sync.policy.set", buildPolicyArgs(rules));
  };
  const ruleKey = (rule: SyncPolicyRule) => `${rule.resourceKind}:${rule.resourceId}`;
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
      <View>
        <SectionLabel colors={props.colors}>Что этот компьютер получает</SectionLabel>
        <Card colors={props.colors}>
          {policy().rules.length ? (
            policy().rules.map((rule, index, list) => (
              <CardRow
                key={ruleKey(rule)}
                colors={props.colors}
                title={rule.resourceId}
                subtitle={`${rule.resourceKind} · ${MODE_LABEL[rule.mode] ?? rule.mode}`}
                last={index === list.length - 1 && !addingRule()}
                right={
                  <View class="flex-row items-center gap-2">
                    <PillButton
                      colors={props.colors}
                      label={MODE_LABEL[rule.mode] ?? rule.mode}
                      onPress={() => cycleMode(rule)}
                    />
                    <PillButton
                      colors={props.colors}
                      tone="danger"
                      label="Удалить"
                      onPress={() => removeRule(rule)}
                    />
                  </View>
                }
              />
            ))
          ) : (
            <CardRow
              colors={props.colors}
              title={policy().profileId ? "Нет правил" : "Профиль не настроен"}
              subtitle={
                policy().profileId && policy().active
                  ? "Профиль активен, но правил нет: данные не принимаются. Добавьте правило."
                  : "Добавьте правило, чтобы выбрать, какие данные этот компьютер принимает от связанных устройств."
              }
              last={!addingRule()}
            />
          )}
          {addingRule() ? (
            <View
              style={{
                paddingLeft: 16,
                paddingRight: 16,
                paddingTop: 10,
                paddingBottom: 10,
                gap: 8,
                borderTopWidth: policy().rules.length ? 1 : 0,
                borderColor: props.colors.border,
              }}
            >
              <View class="flex-row items-center gap-2">
                <Text style={{ fontSize: 12, color: props.colors.muted, width: 40 }}>Тип</Text>
                {RESOURCE_KINDS.map((kind) => (
                  <PillButton
                    key={kind.id}
                    colors={props.colors}
                    tone={newRuleKind() === kind.id ? "accent" : "neutral"}
                    label={kind.label}
                    onPress={() => newRuleKind.set(kind.id)}
                  />
                ))}
              </View>
              <View class="flex-row items-center gap-2">
                <Text style={{ fontSize: 12, color: props.colors.muted, width: 40 }}>ID</Text>
                <View class="flex-1">
                  <TextInput
                    colors={props.colors}
                    value={newRuleId()}
                    placeholder="core.task"
                    accessibilityLabel="ID ресурса"
                    onChange={(value) => newRuleId.set(value)}
                  />
                </View>
              </View>
              <View class="flex-row items-center gap-2">
                <Text style={{ fontSize: 12, color: props.colors.muted, width: 40 }}>Режим</Text>
                {(["full", "metadata", "none"] as SyncMode[]).map((mode) => (
                  <PillButton
                    key={mode}
                    colors={props.colors}
                    tone={newRuleMode() === mode ? "accent" : "neutral"}
                    label={MODE_LABEL[mode]}
                    onPress={() => newRuleMode.set(mode)}
                  />
                ))}
              </View>
              <View class="flex-row items-center justify-end gap-2">
                <PillButton
                  colors={props.colors}
                  label="Отмена"
                  onPress={() => {
                    addingRule.set(false);
                    newRuleId.set("");
                  }}
                />
                <PillButton
                  colors={props.colors}
                  tone="accent"
                  label="Добавить"
                  disabled={!newRuleId().trim()}
                  onPress={addRule}
                />
              </View>
            </View>
          ) : (
            <CardRow
              colors={props.colors}
              title="Добавить правило"
              subtitle="Выберите тип данных и режим получения."
              last
              right={
                <PillButton
                  colors={props.colors}
                  tone="accent"
                  label="Добавить"
                  onPress={() => addingRule.set(true)}
                />
              }
            />
          )}
        </Card>
      </View>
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
      {/* The «Узлы» sections: the local node card, the paired remotes' relayed
          status and diagnostics, through the existing node.* commands. They
          are sections here because a route of their own is registered in the
          bridge (manager/src), which this change may not touch — see the
          component's doc. */}
      <NodesSections {...props} />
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
