import { Text, View } from "nsh";
import { CardRow, PillButton, StatusDot } from "../nsh-ui";
import { Card, SectionLabel } from "../page";
import type { PageProps } from "../commands";
import { Page } from "../page";
import { ConnectorDialog, ConnectorStore, connectFor } from "./connectors";

export function DevicesPage(props: PageProps) {
  const state = () => props.state();
  const peers = () => state().sync.peers;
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
            peers().map((device, index, list) => (
              <CardRow
                key={device.id}
                colors={props.colors}
                icon="monitor"
                iconFill={props.colors.raised}
                title={device.name}
                subtitle={device.status === "online" ? "Онлайн" : "Не в сети"}
                last={index === list.length - 1}
                right={
                  <View class="flex-row items-center gap-2">
                    <StatusDot
                      colors={props.colors}
                      tone={device.status === "online" ? "success" : "muted"}
                    />
                    <PillButton
                      colors={props.colors}
                      tone="danger"
                      label="Отключить"
                      onPress={() => props.onCommand("device.unlink", { id: device.id })}
                    />
                  </View>
                }
              />
            ))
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
      {connectFor() ? ConnectorDialog(props) : null}
    </Page>
  );
}
