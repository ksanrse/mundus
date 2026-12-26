import { CardRow } from "../nsh-ui";
import { Card } from "../page";
import type { PageProps } from "../commands";
import type { NodeAnswer } from "../nodesAsk";
import { dataRows, diagStateLine } from "../nodesFormat";

/** One diagnostics read: its state line, then the answer's own fields as
 * rows — the diag payload shapes belong to the ops contract, so they are
 * rendered defensively, never assumed. Everything reactive is read inside
 * JSX, the way the pages' pattern requires. */
export function DiagCard(props: {
  colors: PageProps["colors"];
  title: string;
  answer: NodeAnswer | undefined;
}) {
  const rows = () => (props.answer?.state === "ok" ? dataRows(props.answer.data) : []);
  return (
    <Card colors={props.colors}>
      <CardRow
        colors={props.colors}
        title={props.title}
        subtitle={diagStateLine(props.answer)}
        last={rows().length === 0}
      />
      {rows().map((row, index) => (
        <CardRow
          key={`${row.label}-${index}`}
          colors={props.colors}
          title={row.label}
          subtitle={row.value}
          last={index === rows().length - 1}
        />
      ))}
    </Card>
  );
}
