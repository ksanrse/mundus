import { signal, Text, View } from "nsh";
import { CardRow, PillButton } from "../nsh-ui";
import { Card, SectionLabel } from "../page";
import type { PageProps } from "../commands";
import type { RemotePolicy } from "../commands";
import type { NodeAnswer } from "../nodesAsk";
import { enqueueControl, latestAnswer } from "../nodesAsk";
import { controlLine, diagStateLine } from "../nodesFormat";

/**
 * The policy section for the selected node: view the target's active profile
 * (`node.policy.get` — get returns the ACTIVE profile only) and edit+save it
 * (`node.policy.set` with the wire document; `expected_revision` is read from
 * the get answer before every save — optimistic concurrency).
 *
 * The wire document is snake_case with `deny_unknown_fields` while the get
 * answer names the same fields camelCase, so the translation lives here.
 *
 * The save is warned and confirmed: a remote policy.set rewrites the
 * target's OWN local active profile, so the change affects ALL of the
 * selected node's sync relationships — its sync with every peer — not just
 * the connection to this computer. The warning sits next to the save action
 * and the confirm step repeats it for acknowledgment.
 */

/** One rule as the section edits it (the get answer's camelCase). */
type DraftRule = {
  resourceKind: string;
  resourceId: string;
  mode: string;
  filter: Record<string, unknown>;
};

/** The target's active profile as the section reads it. */
type RemoteProfileView = {
  profileId: string;
  revision: number;
  name: string;
  active: boolean;
  rules: DraftRule[];
};

/** The next mode in the cycle: full → metadata → none → full. Narrowing never
 * deletes local data; widening uses the kernel's existing backfill. */
const NEXT_MODE: Record<string, string> = { full: "metadata", metadata: "none", none: "full" };
const MODE_LABEL: Record<string, string> = {
  full: "Полно",
  metadata: "Метаданные",
  none: "Нет",
};

/** The edited rules per target node; absent means «as the get answer had
 * them». Cleared on save — the follow-up get answer refreshes the view. */
const drafts = signal<Record<string, DraftRule[]>>({});

/** The target whose save awaits confirmation, warned that the change affects
 * all of the node's sync relationships. */
const confirmSave = signal("");

/** The warning next to the save action and repeated by the confirm step. */
const ALL_CONNECTIONS_WARNING =
  "Затронет ВСЕ связи узла: профиль общий для его синхронизации с каждым пиром";

/** The `node.policy.get` answer as a view model, defensively; null when the
 * target has no active profile. */
function policyFromAnswer(data: unknown): RemoteProfileView | null {
  if (data === null || data === undefined || typeof data !== "object") return null;
  const profile = data as Record<string, unknown>;
  const rules = Array.isArray(profile.rules) ? profile.rules : [];
  return {
    profileId: String(profile.profileId ?? ""),
    revision: Number(profile.revision ?? 0),
    name: String(profile.name ?? ""),
    active: profile.active === true,
    rules: rules.map((rule) => {
      const entry = rule as Record<string, unknown>;
      return {
        resourceKind: String(entry?.resourceKind ?? ""),
        resourceId: String(entry?.resourceId ?? ""),
        mode: String(entry?.mode ?? "none"),
        filter: (entry?.filter ?? {}) as Record<string, unknown>,
      };
    }),
  };
}

/** The wire document a save press carries: snake_case, with the revision the
 * get answer carried. */
function toWirePolicy(profile: RemoteProfileView, rules: DraftRule[]): RemotePolicy {
  return {
    profile_id: profile.profileId,
    name: profile.name,
    active: profile.active,
    expected_revision: profile.revision,
    rules: rules.map((rule) => ({
      resource_kind: rule.resourceKind,
      resource_id: rule.resourceId,
      mode: rule.mode,
      filter: rule.filter,
    })),
  };
}

export function NodePolicySection(props: {
  colors: PageProps["colors"];
  target: string;
  targetName: string;
  getAnswer: NodeAnswer | undefined;
}) {
  const colors = props.colors;
  const target = () => props.target;
  const profile = () =>
    props.getAnswer?.state === "ok" || props.getAnswer?.state === "stale"
      ? policyFromAnswer(props.getAnswer.data)
      : undefined;
  const rules = () => drafts()[target()] ?? profile()?.rules ?? [];
  const saved = () => latestAnswer(["node.policy.set"], target());
  const confirming = () => confirmSave() === target();

  const cycle = (index: number) => {
    const current = rules();
    if (!current.length) return;
    drafts.set({
      ...drafts(),
      [target()]: current.map((rule, i) =>
        i === index ? { ...rule, mode: NEXT_MODE[rule.mode] ?? "none" } : rule,
      ),
    });
  };
  const save = () => {
    const current = profile();
    if (!current) return;
    const edited = rules();
    confirmSave.set("");
    const next = { ...drafts() };
    delete next[target()];
    drafts.set(next);
    enqueueControl({
      command: "node.policy.set",
      node: target(),
      policy: toWirePolicy(current, edited),
    });
  };

  return (
    <View>
      <SectionLabel colors={colors}>{`Политика · ${props.targetName}`}</SectionLabel>
      <Text style={{ fontSize: 12, lineHeight: 17, color: colors.muted, marginBottom: 8 }}>
        Чтение возвращает только активный профиль узла; сохранение проверяет revision.
      </Text>
      <Card colors={colors}>
        <CardRow
          colors={colors}
          title="Профиль"
          subtitle={diagStateLine(props.getAnswer)}
          last={!profile()}
        />
        {profile() === null ? (
          <CardRow
            colors={colors}
            title="Активного профиля нет"
            subtitle="Узел ничего не принимает: профиль не создан или неактивен"
            last
          />
        ) : profile() ? (
          <>
            <CardRow
              colors={colors}
              title={profile()!.name || profile()!.profileId}
              subtitle={`${profile()!.active ? "активен" : "неактивен"} · revision ${profile()!.revision}`}
              last={rules().length === 0 && !saved()}
            />
            {rules().map((rule, index, list) => (
              <CardRow
                key={`${rule.resourceKind}:${rule.resourceId}`}
                colors={colors}
                title={rule.resourceId}
                subtitle={rule.resourceKind}
                last={index === list.length - 1 && !saved()}
                right={
                  <PillButton
                    colors={colors}
                    label={MODE_LABEL[rule.mode] ?? rule.mode}
                    onPress={() => cycle(index)}
                  />
                }
              />
            ))}
            {rules().length ? (
              confirming() ? (
                <CardRow
                  colors={colors}
                  title="Подтвердите сохранение"
                  subtitle={`${ALL_CONNECTIONS_WARNING}. Подтвердите сохранение.`}
                  last={!saved()}
                  right={
                    <View class="flex-row items-center gap-2">
                      <PillButton
                        colors={colors}
                        label="Отмена"
                        onPress={() => confirmSave.set("")}
                      />
                      <PillButton
                        colors={colors}
                        tone="accent"
                        label="Да, сохранить"
                        onPress={save}
                      />
                    </View>
                  }
                />
              ) : (
                <CardRow
                  colors={colors}
                  title="Сохранение профиля"
                  subtitle={`${ALL_CONNECTIONS_WARNING} · revision проверяется`}
                  last={!saved()}
                  right={
                    <PillButton
                      colors={colors}
                      tone="accent"
                      label="Сохранить"
                      onPress={() => confirmSave.set(target())}
                    />
                  }
                />
              )
            ) : null}
          </>
        ) : null}
        {saved() ? (
          <CardRow
            colors={colors}
            title="Результат сохранения"
            subtitle={controlLine(saved())}
            last
          />
        ) : null}
      </Card>
    </View>
  );
}
