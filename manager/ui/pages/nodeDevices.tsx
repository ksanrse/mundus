import { signal, Text, View } from "nsh";
import { CardRow, PillButton } from "../nsh-ui";
import { Card, SectionLabel } from "../page";
import type { PageProps } from "../commands";
import type { NodeAnswer } from "../nodesAsk";
import { enqueueControl, latestAnswer } from "../nodesAsk";
import { controlLine, peerEntries } from "../nodesFormat";
import type { RemotePeerEntry } from "../nodesFormat";

/**
 * The devices section for the selected node: the target's own peer list
 * (`node.peers`) with the two device commands — «Отозвать» (`node.revoke`,
 * declines a PENDING pairing only; anything else comes back as the target's
 * own refusal, shown honestly) and «Отключить» (`node.device.disable`, the
 * effective revocation: the peer loses access on reconnect). Disable is
 * destructive, so it asks first, inline on the row.
 */

/** The device whose disable awaits confirmation, as `target:deviceId`. */
const confirmDisable = signal("");

export function NodeDevicesSection(props: {
  colors: PageProps["colors"];
  target: string;
  targetName: string;
  peersAnswer: NodeAnswer | undefined;
}) {
  const colors = props.colors;
  const peers = () => peerEntries(props.peersAnswer);
  const confirming = () => confirmDisable();

  const revoke = (deviceId: string) =>
    enqueueControl({ command: "node.revoke", node: props.target, deviceId });
  const disable = (deviceId: string) => {
    confirmDisable.set("");
    enqueueControl({ command: "node.device.disable", node: props.target, deviceId });
  };

  return (
    <View>
      <SectionLabel colors={colors}>{`Устройства · ${props.targetName}`}</SectionLabel>
      <Text style={{ fontSize: 12, lineHeight: 17, color: colors.muted, marginBottom: 8 }}>
        Отозвать отклоняет ожидающее подключение. Отключить отзывает доступ: устройство потеряет его
        при переподключении.
      </Text>
      <Card colors={colors}>
        {peers() === null ? (
          <CardRow
            colors={colors}
            title="Список устройств"
            subtitle={peersStateLine(props.peersAnswer)}
            last
          />
        ) : peers()!.length === 0 ? (
          <CardRow
            colors={colors}
            title="У узла нет подключённых устройств"
            subtitle="Список придёт с следующим опросом"
            last
          />
        ) : (
          peers()!.map((peer, index, list) => (
            <DeviceRows
              key={peer.deviceId}
              colors={colors}
              target={props.target}
              peer={peer}
              confirming={confirming() === `${props.target}:${peer.deviceId}`}
              last={index === list.length - 1}
              onRevoke={() => revoke(peer.deviceId)}
              onAskDisable={() => confirmDisable.set(`${props.target}:${peer.deviceId}`)}
              onCancel={() => confirmDisable.set("")}
              onDisable={() => disable(peer.deviceId)}
            />
          ))
        )}
      </Card>
    </View>
  );
}

function peersStateLine(answer: NodeAnswer | undefined): string {
  if (!answer || answer.state === "loading") return "Опрашиваем список устройств…";
  if (answer.state === "error") return answer.message;
  if (answer.state === "timeout") return "Узел не ответил за 20 с";
  return "Нет свежего ответа · показаны данные прошлого опроса";
}

/** One peer of the target: its row with the two commands (disable asks
 * first), then the feedback line of the latest press on that device. */
function DeviceRows(props: {
  colors: PageProps["colors"];
  target: string;
  peer: RemotePeerEntry;
  confirming: boolean;
  last: boolean;
  onRevoke: () => void;
  onAskDisable: () => void;
  onCancel: () => void;
  onDisable: () => void;
}) {
  const colors = props.colors;
  const feedback = () =>
    latestAnswer(["node.revoke", "node.device.disable"], props.target, props.peer.deviceId);
  return (
    <>
      <CardRow
        colors={colors}
        title={props.peer.deviceName || props.peer.deviceId}
        subtitle={
          props.confirming
            ? "Отключить? Устройство потеряет доступ при переподключении."
            : [props.peer.platform, props.peer.appVersion].filter(Boolean).join(" · ") ||
              props.peer.deviceId
        }
        last={false}
        right={
          props.confirming ? (
            <View class="flex-row items-center gap-2">
              <PillButton colors={colors} label="Отмена" onPress={props.onCancel} />
              <PillButton
                colors={colors}
                tone="danger"
                label="Да, отключить"
                onPress={props.onDisable}
              />
            </View>
          ) : (
            <View class="flex-row items-center gap-2">
              <PillButton colors={colors} label="Отозвать" onPress={props.onRevoke} />
              <PillButton
                colors={colors}
                tone="danger"
                label="Отключить"
                onPress={props.onAskDisable}
              />
            </View>
          )
        }
      />
      <CardRow
        colors={colors}
        title="Устройство"
        subtitle={controlLine(feedback()) || props.peer.deviceId}
        last={props.last}
      />
    </>
  );
}
