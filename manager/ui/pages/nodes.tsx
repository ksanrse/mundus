import { cleanup, effect, Text, View, untracked } from "nsh";
import { CardRow, PillButton, StatusDot } from "@/nsh-ui";
import { Card, SectionLabel } from "@/page";
import type { PageProps } from "@/commands";
import { statusLabel } from "@/state";
import {
  answerFor,
  disposeNodes,
  effectiveDiagTarget,
  initNodes,
  refreshNodes,
  setDiagTarget,
  syncNodes,
} from "@/nodesAsk";
import { localNodeReachability, reachLine, remotesOf } from "@/nodesFormat";
import { NodeDevicesSection } from "@/pages/nodeDevices";
import { DiagCard } from "@/pages/nodeDiag";
import { NodePolicySection } from "@/pages/nodePolicy";
import { PeerRows } from "@/pages/nodePeers";

/**
 * The «Узлы» sections: the local node card, the paired remotes with their
 * relayed status and sync controls, the target's devices and policy, and
 * diagnostics — all through the existing `node.*` commands.
 *
 * Why these are sections of the Devices page and not a page of their own: a
 * route the sidebar can open is registered in the bridge's ROUTES list
 * (manager/src/bridge.rs), which this change may not touch, and the bridge
 * bounces any unregistered route back to «Сервер». The sections are a
 * self-contained component, so registering a «Узлы» route later is a
 * one-line bridge change plus moving this component into `renderPage`.
 *
 * Why the paired remotes are enumerated from the Engine's sync snapshot and
 * not from `node.peers`: the management contract addresses `node.peers` at a
 * REMOTE target — it answers that target's own peer list, and the kernel
 * refuses the local node as a target (`bad_request`) for every management
 * op, `node.status` included. The local node's own peer list reaches the
 * pages only as `state.sync.peers`.
 *
 * Sync controls offer PAUSE and RESUME only — never STOP (it tears down the
 * transport and the management channel dies with it) and never START (the
 * kernel refuses a stopped target: no stored start params; start works only
 * as a restart of a running target, which this UI does not offer).
 *
 * Every read of changing state is a function called inside JSX — a component
 * body runs once here, and only JSX expressions re-evaluate.
 */
export function NodesSections(props: PageProps) {
  const state = () => props.state();
  initNodes((ask) =>
    props.onCommand(ask.command, {
      id: ask.node,
      ...(ask.deviceId ? { device_id: ask.deviceId } : {}),
      ...(ask.policy ? { policy: ask.policy } : {}),
    }),
  );
  cleanup(() => disposeNodes());
  // Every state push feeds the asking machinery; untracked, so the
  // machinery's own signals never re-subscribe this effect.
  effect(() => {
    const next = state();
    untracked(() => syncNodes(next));
  });

  const remotes = () => remotesOf(state());
  const reach = () => localNodeReachability(state(), answerFor);
  const target = () => effectiveDiagTarget(state());
  const targetName = () => remotes().find((peer) => peer.id === target())?.name ?? target();
  const localId = () => state().registry?.localDeviceId ?? "";
  const online = () => remotes().filter((peer) => peer.status === "online").length;

  return (
    <>
      <View>
        <SectionLabel colors={props.colors}>Узел этого компьютера</SectionLabel>
        <Card colors={props.colors}>
          <CardRow
            colors={props.colors}
            icon="monitor"
            iconFill={props.colors.raised}
            accent={props.colors.accent}
            title={state().client.name}
            subtitle={
              localId() ? `ID узла: ${localId()}` : "ID узла появится, когда движок ответит"
            }
            right={
              <StatusDot
                colors={props.colors}
                tone={reach() === "up" ? "success" : reach() === "down" ? "danger" : "muted"}
              />
            }
            last={false}
          />
          <CardRow
            colors={props.colors}
            title="Движок"
            subtitle={statusLabel(state().engine.status)}
            last={false}
          />
          <CardRow
            colors={props.colors}
            title="Синхронизация"
            subtitle={state().sync.running ? "Включена" : "Выключена"}
            last={false}
          />
          <CardRow
            colors={props.colors}
            title="Контрольный API узла"
            subtitle={reachLine(reach())}
            last={false}
          />
          <CardRow
            colors={props.colors}
            title="Связанных узлов"
            subtitle={`${remotes().length}${remotes().length ? ` · в сети ${online()}` : ""}`}
            last
          />
        </Card>
      </View>

      {reach() === "down" ? (
        <View>
          <SectionLabel colors={props.colors}>Связанные узлы</SectionLabel>
          <Card colors={props.colors}>
            <CardRow
              colors={props.colors}
              title="Локальный узел не запущен"
              subtitle="Статусы и диагностика связанных узлов появятся, когда узел на этом компьютере запустится."
              last
            />
          </Card>
        </View>
      ) : (
        <>
          <View>
            <SectionLabel
              colors={props.colors}
              right={
                <View class="flex-row items-center gap-2">
                  <Text style={{ fontSize: 12, color: props.colors.muted }}>
                    автообновление 30 с
                  </Text>
                  <PillButton
                    colors={props.colors}
                    label="Обновить"
                    onPress={() => refreshNodes(state())}
                  />
                </View>
              }
            >
              Связанные узлы
            </SectionLabel>
            <Card colors={props.colors}>
              {remotes().length ? (
                remotes().map((peer, index, list) => (
                  <PeerRows
                    key={peer.id}
                    colors={props.colors}
                    peer={peer}
                    status={answerFor("node.status", peer.id)}
                    seen={answerFor("node.peers", peer.id)}
                    selected={target() === peer.id}
                    last={index === list.length - 1}
                    onSelect={() => setDiagTarget(peer.id)}
                  />
                ))
              ) : (
                <CardRow
                  colors={props.colors}
                  title="Пока никого"
                  subtitle="Подключите второе устройство, чтобы увидеть его статус и диагностику"
                  last
                />
              )}
            </Card>
          </View>

          {target() ? (
            <>
              <NodeDevicesSection
                colors={props.colors}
                target={target()}
                targetName={targetName()}
                peersAnswer={answerFor("node.peers", target())}
              />
              <NodePolicySection
                colors={props.colors}
                target={target()}
                targetName={targetName()}
                getAnswer={answerFor("node.policy.get", target())}
              />
            </>
          ) : null}

          <View>
            <SectionLabel colors={props.colors}>
              {target() ? `Диагностика · ${targetName()}` : "Диагностика"}
            </SectionLabel>
            {target() ? (
              <>
                {remotes().length > 1 ? (
                  <Text
                    style={{
                      fontSize: 12,
                      lineHeight: 17,
                      color: props.colors.muted,
                      marginBottom: 8,
                    }}
                  >
                    Нажмите строку узла выше, чтобы выбрать его для устройств, политики и
                    диагностики.
                  </Text>
                ) : null}
                <DiagCard
                  colors={props.colors}
                  title="Сводка"
                  answer={answerFor("node.diag.summary", target())}
                />
                <View style={{ height: 8 }} />
                <DiagCard
                  colors={props.colors}
                  title="Хранилище"
                  answer={answerFor("node.diag.storage", target())}
                />
              </>
            ) : (
              <Card colors={props.colors}>
                <CardRow
                  colors={props.colors}
                  title="Нет узлов для диагностики"
                  subtitle="Диагностика читается со связанных узлов через локальный узел"
                  last
                />
              </Card>
            )}
          </View>
        </>
      )}
    </>
  );
}
