import { signal, Text, View } from "nsh";
import { PillButton, TextInput } from "@/nsh-ui";
import { Card, CardRow, SectionLabel } from "@/page";
import type { CommandArgs, PageProps } from "@/commands";
import type { SyncMode, SyncPolicyRule } from "@/state";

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

/** The add-rule form state. The form doubles as profile creation: submitting
 * the first rule against a null profile creates it. */
const addingRule = signal(false);
const newRuleKind = signal<string>("type");
const newRuleId = signal("");
const newRuleMode = signal<SyncMode>("full");

/** Receiver-owned sync policy rules («Что этот компьютер получает»). */
export function SyncPolicySection(props: PageProps) {
  const state = () => props.state();
  const policy = () => state().syncPolicy;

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

  const cycleMode = (rule: SyncPolicyRule) => {
    const rules = policy().rules.map((existing) =>
      existing.resourceKind === rule.resourceKind && existing.resourceId === rule.resourceId
        ? { ...existing, mode: NEXT_MODE[existing.mode] }
        : existing,
    );
    props.onCommand("sync.policy.set", buildPolicyArgs(rules));
  };

  const removeRule = (rule: SyncPolicyRule) => {
    const rules = policy().rules.filter(
      (existing) =>
        !(existing.resourceKind === rule.resourceKind && existing.resourceId === rule.resourceId),
    );
    props.onCommand("sync.policy.set", buildPolicyArgs(rules));
  };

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
  );
}
