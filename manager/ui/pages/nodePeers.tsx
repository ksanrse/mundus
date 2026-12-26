import { Text, View } from "nsh";
import { CardRow, PillButton, StatusDot } from "../nsh-ui";
import type { PageProps } from "../commands";
import type { NodeAnswer } from "../nodesAsk";
import { enqueueControl, latestAnswer } from "../nodesAsk";
import { controlLine, dotTone, peersLine, statusFlag, statusLine } from "../nodesFormat";

/** One paired remote: its relayed status row with the sync control (pause /
 * resume — never stop or start, see the module doc of `nodes.tsx`), the row
 * with the remote's own peer list, and the control's feedback line.
 * Pressing the status row selects the node for the target sections. */
export function PeerRows(props: {
  colors: PageProps["colors"];
  peer: { id: string; name: string };
  status: NodeAnswer | undefined;
  seen: NodeAnswer | undefined;
  selected: boolean;
  last: boolean;
  onSelect: () => void;
}) {
  const colors = props.colors;
  const paused = () => statusFlag(props.status, "paused") === true;
  const running = () => statusFlag(props.status, "running");
  const control = () => latestAnswer(["node.sync.pause", "node.sync.resume"], props.peer.id);
  const busy = () => control()?.answer.state === "loading";
  const toggle = () =>
    enqueueControl({
      command: paused() ? "node.sync.resume" : "node.sync.pause",
      node: props.peer.id,
    });
  return (
    <>
      <CardRow
        colors={colors}
        title={props.peer.name}
        subtitle={statusLine(props.status, props.peer.name)}
        onPress={props.onSelect}
        right={
          <View class="flex-row items-center gap-2">
            {props.selected ? (
              <Text style={{ fontSize: 12, color: colors.accent }}>диагностика</Text>
            ) : null}
            <PillButton
              colors={colors}
              label={paused() ? "Продолжить" : "Пауза"}
              disabled={busy() || running() === false}
              onPress={toggle}
            />
            <StatusDot colors={colors} tone={dotTone(props.status)} />
          </View>
        }
        last={false}
      />
      <CardRow
        colors={colors}
        title="Его список узлов"
        subtitle={peersLine(props.seen)}
        last={false}
      />
      <CardRow
        colors={colors}
        title="Управление"
        subtitle={
          controlLine(control()) || "Пауза останавливает данные, канал управления остаётся живым"
        }
        last={props.last}
      />
    </>
  );
}
