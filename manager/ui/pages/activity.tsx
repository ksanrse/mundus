import { effect, signal, Text, View } from "nsh";
import { CardRow, PillButton } from "../nsh-ui";
import { Card, Page, Pending, SectionLabel } from "../page";
import { ActivityChart } from "../ditherChart";
import type { PageProps } from "../commands";
import type { ActivityApp, ActivityInterval, ActivityPeriod } from "../state";
import { activityDetail, duration, isRead } from "../state";

/**
 * Время в приложениях. The Engine keeps usage as compact spans of one UTC day
 * and answers them paged (`usage.timeline`); this page asks for the local range
 * it wants, and the Manager clips that range exactly, so a span that started
 * before local midnight counts for the part inside it. Idle time is the Engine's
 * own flag, shown apart: a window left in front while the person is away is not
 * time in the app.
 */

const PERIODS: { id: ActivityPeriod; label: string }[] = [
  { id: "week", label: "Неделя" },
  { id: "month", label: "Месяц" },
  { id: "year", label: "Год" },
  { id: "all", label: "Всё" },
];
/** The switch's geometry: four segments of 88 points in a 356-point pill. */
const SEGMENT = 88;

/** The period the person picked. Module-level, because the page is rebuilt
 * every time the sidebar comes back to it and the choice is not a page's state
 * it should lose. */
const chosen = signal<ActivityPeriod>("week");
/** The application whose stretches are open, if any. */
const expanded = signal("");
/** How many stretches one drilldown draws before it stops listing them. */
const INTERVALS_SHOWN = 60;

/**
 * The local range of one period: midnight of the first local day, to now. The
 * calendar question — which day is today, where midnight was — belongs to the
 * page's `Date`, and the Engine only knows UTC days.
 */
export function rangeFor(period: ActivityPeriod): { fromMs: number; toMs: number } {
  const now = new Date();
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  // «Всё время» asks for the whole span there is: the Manager refuses a range
  // longer than 1100 days (`MAX_RANGE_DAYS` in `src/activity.rs`), so the page
  // caps itself at 1099.
  const back = period === "week" ? 6 : period === "month" ? 29 : period === "year" ? 364 : 1099;
  start.setDate(start.getDate() - back);
  return { fromMs: start.getTime(), toMs: now.getTime() };
}

function clock(milliseconds: number): string {
  const date = new Date(milliseconds);
  const hours = String(date.getHours()).padStart(2, "0");
  const minutes = String(date.getMinutes()).padStart(2, "0");
  return `${hours}:${minutes}`;
}

function shortDate(milliseconds: number): string {
  const date = new Date(milliseconds);
  const day = String(date.getDate()).padStart(2, "0");
  const month = String(date.getMonth() + 1).padStart(2, "0");
  return `${day}.${month}`;
}

/** The line under the total: what exactly was read. Without an answer yet the
 * page's own range stands in, so the line names the period being read instead
 * of saying nothing. */
function rangeLabel(period: ActivityPeriod, fromMs: number, toMs: number): string {
  if (period === "all") return "за всё время";
  const range = fromMs && toMs ? { fromMs, toMs } : rangeFor(period);
  return `${shortDate(range.fromMs)} – ${shortDate(range.toMs)}`;
}

function share(app: ActivityApp, total: number): string {
  if (!total) return "";
  return `${Math.round((app.activeMs / total) * 100)}%`;
}

function IntervalLine(props: { interval: ActivityInterval; colors: PageProps["colors"] }) {
  const length = props.interval.endMs - props.interval.startMs;
  const start = props.interval.startMs,
    end = props.interval.endMs;
  const ending =
    shortDate(start) === shortDate(end) ? clock(end) : shortDate(end) + " " + clock(end);
  const span = shortDate(start) + "  " + clock(start) + " – " + ending;
  return (
    <View class="flex-row items-center" style={{ gap: 8, paddingVertical: 2 }}>
      <Text class="font-mono" style={{ fontSize: 12, color: props.colors.foreground }}>
        {span}
      </Text>
      <Text style={{ fontSize: 12, color: props.colors.muted }}>
        {props.interval.idle ? `простой · ${duration(length)}` : duration(length)}
      </Text>
    </View>
  );
}

function Intervals(props: { app: ActivityApp; colors: PageProps["colors"] }) {
  const detail = () => activityDetail();
  const mine = () => (detail()?.id === props.app.id ? detail()!.intervals : null);
  return (
    <View style={{ paddingLeft: 12, paddingRight: 12, paddingBottom: 10 }}>
      {!mine()?.length ? (
        <Text style={{ fontSize: 12, color: props.colors.muted }}>
          {mine() ? "Интервалов нет" : "Читаем интервалы…"}
        </Text>
      ) : null}
      {mine()
        ?.slice(0, INTERVALS_SHOWN)
        .map((interval, index) => (
          <IntervalLine
            key={`${interval.startMs}-${index}`}
            interval={interval}
            colors={props.colors}
          />
        ))}
      {(mine()?.length ?? 0) > INTERVALS_SHOWN ? (
        <Text style={{ fontSize: 12, color: props.colors.muted }}>
          {`…и ещё ${(mine()?.length ?? 0) - INTERVALS_SHOWN}`}
        </Text>
      ) : null}
    </View>
  );
}

/**
 * The period switch: one pill with a thumb that slides under the picked segment.
 * It stays inline in the page's JSX — nsh re-runs only the expressions that
 * read a signal where they stand, and a component's props are read once.
 */
function PeriodSwitch(props: {
  colors: PageProps["colors"];
  pick: (period: ActivityPeriod) => void;
}) {
  const index = () => PERIODS.findIndex((period) => period.id === chosen());
  return (
    <View class="items-center">
      <View
        class="flex-row"
        style={{
          position: "relative",
          width: PERIODS.length * SEGMENT + 4,
          height: 27,
          padding: 2,
          borderRadius: 999,
          borderWidth: 1,
          borderColor: props.colors.border,
          backgroundColor: props.colors.raised,
        }}
      >
        <View
          style={{
            position: "absolute",
            top: 2,
            width: SEGMENT,
            height: 23,
            borderRadius: 999,
            backgroundColor: props.colors.accent,
            left: 2 + index() * SEGMENT,
            transitionProperty: "all",
            transitionDuration: 100,
            transitionTimingFunction: "ease-in-out",
          }}
        />
        {PERIODS.map((period) => (
          <View
            onPress={() => props.pick(period.id)}
            testID={`period-${period.id}`}
            role="button"
            accessibilityLabel={period.label}
            class="items-center justify-center"
            style={{ width: SEGMENT, height: 23 }}
          >
            <Text
              style={{
                fontSize: 13,
                lineHeight: 15,
                fontWeight: "500",
                color: chosen() === period.id ? props.colors.accentText : props.colors.muted,
              }}
            >
              {period.label}
            </Text>
          </View>
        ))}
      </View>
    </View>
  );
}

export function ActivityPage(props: PageProps) {
  const activity = () => props.state().activity;
  const apps = () => activity().apps;
  const total = () => activity().activeMs + activity().idleMs;
  /** The spans of a month are summed before the page shows a number, so the
   * first read of a period takes a moment: a skeleton meanwhile, never
   * «нечего показать». */
  const cold = () => !isRead(props.state(), "activity");

  const load = (period: ActivityPeriod) => {
    const range = rangeFor(period);
    props.onCommand("activity.load", { period, fromMs: range.fromMs, toMs: range.toMs });
  };

  // The page asks for its period itself: the route table cannot guess a range,
  // and the answer the host would send for a guessed one is the wrong month.
  effect(() => {
    const period = chosen();
    const range = rangeFor(period);
    props.onCommand("activity.load", { period, fromMs: range.fromMs, toMs: range.toMs });
  });

  const pick = (period: ActivityPeriod) => {
    if (period === chosen()) return;
    // A drilldown belongs to the period it was read in: the stretches of the
    // week are not the stretches of today.
    expanded.set("");
    activityDetail.set(null);
    chosen.set(period);
  };

  const toggle = (app: ActivityApp) => {
    if (expanded() === app.id) {
      expanded.set("");
      return;
    }
    expanded.set(app.id);
    props.onCommand("activity.app", { id: app.id });
  };

  return (
    <Page colors={props.colors} title="Активность">
      <PeriodSwitch colors={props.colors} pick={pick} />
      {activity().error ? (
        <Card colors={props.colors} padded>
          <View style={{ gap: 8 }}>
            <Text style={{ fontSize: 13, fontWeight: "600", color: props.colors.foreground }}>
              Активность не прочитана
            </Text>
            <Text style={{ fontSize: 12, lineHeight: 17, color: props.colors.muted }}>
              {activity().error}
            </Text>
            <View class="flex-row" style={{ gap: 8 }}>
              <PillButton
                colors={props.colors}
                tone="accent"
                label="Повторить"
                onPress={() => load(chosen())}
              />
            </View>
          </View>
        </Card>
      ) : (
        <Pending cold={cold()} colors={props.colors} rows={3}>
          <View>
            <SectionLabel colors={props.colors}>
              {chosen() === "year" || chosen() === "all" ? "По месяцам" : "По дням"}
            </SectionLabel>
            <Card colors={props.colors} padded>
              <View style={{ paddingVertical: 6 }}>
                {ActivityChart({
                  period: chosen(),
                  buckets: activity().buckets ?? [],
                  ink: props.colors.accent,
                  testID: "activity-chart",
                })}
              </View>
            </Card>
          </View>

          <View>
            <SectionLabel colors={props.colors}>За период</SectionLabel>
            <Card colors={props.colors} padded>
              <View style={{ gap: 4 }}>
                <Text
                  style={{
                    fontSize: 28,
                    lineHeight: 34,
                    fontWeight: "600",
                    color: props.colors.foreground,
                  }}
                >
                  {duration(activity().activeMs)}
                </Text>
                <Text style={{ fontSize: 12, lineHeight: 16, color: props.colors.muted }}>
                  {`активно · простой ${duration(activity().idleMs)}`}
                </Text>
                <Text style={{ fontSize: 11.5, lineHeight: 16, color: props.colors.muted }}>
                  {rangeLabel(chosen(), activity().fromMs, activity().toMs)}
                </Text>
              </View>
            </Card>
          </View>

          <View>
            <SectionLabel
              colors={props.colors}
              right={
                activity().warning ? (
                  <Text style={{ fontSize: 12, color: props.colors.muted }}>
                    {activity().warning}
                  </Text>
                ) : null
              }
            >
              Приложения
            </SectionLabel>
            <Card colors={props.colors}>
              {apps().length ? (
                apps().map((app, index) => (
                  <View key={app.id}>
                    <CardRow
                      colors={props.colors}
                      title={app.name}
                      subtitle={`${duration(app.activeMs)} активно · простой ${duration(app.idleMs)}`}
                      onPress={() => toggle(app)}
                      last={index === apps().length - 1 && expanded() !== app.id}
                      right={
                        <Text style={{ fontSize: 12, color: props.colors.muted }}>
                          {share(app, activity().activeMs)}
                        </Text>
                      }
                    />
                    {expanded() === app.id ? <Intervals app={app} colors={props.colors} /> : null}
                  </View>
                ))
              ) : (
                <CardRow
                  colors={props.colors}
                  icon="pulse"
                  iconFill={props.colors.raised}
                  accent={props.colors.muted}
                  title="Пока нечего показать"
                  subtitle={
                    total()
                      ? "Ни одно приложение не было в фокусе"
                      : "Учёт активности выключен или пуст"
                  }
                  last
                />
              )}
            </Card>
          </View>
        </Pending>
      )}
    </Page>
  );
}
