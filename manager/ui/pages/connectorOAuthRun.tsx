import { cleanup, effect, signal, Text, View } from "nsh";
import type { ApplicationTheme } from "@/nsh-ui";
import { STORE_GUTTER } from "@/chrome";
import type { ConnectorOAuthSyncState } from "@/connectorOAuthTypes";
import { ProgressBar, SettingsRow, SettingsSection } from "@/kit";
import { Page } from "@/page";
import type { AppIconVariant } from "@/state";
import {
  ConnectHero,
  createOrbitController,
  type ConnectHeroBadge,
} from "@/pages/obsidianImport/connectHero";

function groupLabel(group?: string): string {
  switch (group) {
    case "legacy":
      return "Активность, тренировки, пульс, сон, SpO2, стресс";
    case "point":
      return "Вес, давление, высота, температура";
    default:
      return "Загрузка данных аккаунта";
  }
}

function formatCount(n: number): string {
  return n.toLocaleString("ru-RU");
}

function formatElapsed(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function formatDuration(ms?: number): string {
  const totalSec = Math.max(0, (ms ?? 0) / 1000);
  if (totalSec < 60) return `${totalSec.toFixed(2)} с`;
  const mins = Math.floor(totalSec / 60);
  const secs = Math.round(totalSec % 60);
  return `${mins} мин ${secs} с`;
}

function ReportRow(props: {
  colors: ApplicationTheme;
  label: string;
  value: string;
  first?: boolean;
}) {
  return (
    <SettingsRow colors={props.colors} first={props.first} title={props.label}>
      <Text
        class="shrink-0"
        style={{ fontSize: 13.5, fontWeight: "500", color: props.colors.foreground }}
      >
        {props.value}
      </Text>
    </SettingsRow>
  );
}

/**
 * Obsidian-style run view for OAuth connectors: orbital `ConnectHero`,
 * centered progress bar while running, and animated numerical report on finish.
 */
export function ConnectorOAuthRun(props: {
  colors: ApplicationTheme;
  appIcon: () => AppIconVariant;
  badge: ConnectHeroBadge;
  syncState: () => ConnectorOAuthSyncState | undefined;
}) {
  const orbit = createOrbitController();
  const elapsedSec = signal(0);

  let timer: ReturnType<typeof setInterval> | undefined;
  let startedAt: number | null = null;
  effect(() => {
    if (props.syncState()?.status === "running") {
      if (startedAt === null) {
        startedAt = Date.now();
      }
      if (!timer) {
        timer = setInterval(() => {
          if (startedAt !== null) elapsedSec.set(Math.floor((Date.now() - startedAt) / 1000));
        }, 1000);
      }
    } else {
      if (timer) {
        clearInterval(timer);
        timer = undefined;
      }
      startedAt = null;
    }
  });
  cleanup(() => {
    if (timer) clearInterval(timer);
  });

  const isRunning = () => props.syncState()?.status === "running";
  const isFileMode = () => props.syncState()?.mode === "file";

  const heroMode = () => {
    const s = props.syncState()?.status;
    if (s === "done") return "done" as const;
    if (s === "error") return "error" as const;
    return "busy" as const;
  };

  const progressPct = () => {
    const st = props.syncState();
    if (st?.status === "done") return 100;
    const p = st?.progress;
    if (!p) {
      return Math.min(85, 8 + ((elapsedSec() * 3) % 75));
    }
    const gIdx = Math.max(0, (p.groupIndex ?? 1) - 1);
    const gTotal = Math.max(1, p.groupTotal ?? 2);
    const base = (gIdx / gTotal) * 100;
    const within =
      p.streamsTotal && p.streamsTotal > 0
        ? Math.min(1, (p.streamsDone ?? 0) / p.streamsTotal) * (100 / gTotal)
        : 0;
    return Math.min(98, Math.max(4, Math.round(base + within)));
  };

  const heroSubtitle = () => {
    const st = props.syncState();
    if (st?.status === "running") {
      if (st.mode === "file") {
        return st.fileName ? `Импорт файла ${st.fileName}` : "Импорт JSON-файла";
      }
      const p = st.progress;
      if (!p) return "Загрузка данных аккаунта";
      const label = groupLabel(p.group);
      return p.stream ? `${label} · ${p.stream}` : label;
    }
    if (st?.status === "done") {
      return st.mode === "file"
        ? `Импорт завершён за ${formatDuration(st.durationMs)}`
        : `Синхронизация завершена за ${formatDuration(st.durationMs)}`;
    }
    if (st?.status === "error") {
      return st.error || (st.mode === "file" ? "Ошибка импорта файла" : "Ошибка синхронизации");
    }
    return "Подготовка синхронизации";
  };

  const progressMeta = () => {
    const p = props.syncState()?.progress;
    const parts: string[] = [];
    if (p?.streamsTotal) parts.push(`Потоков: ${p.streamsDone ?? 0} / ${p.streamsTotal}`);
    if (p?.pagesSynced) parts.push(`Страниц: ${formatCount(p.pagesSynced)}`);
    if (p?.metricsWritten) parts.push(`Замеров: ${formatCount(p.metricsWritten)}`);
    if (p?.objectsWritten) parts.push(`Карточек: ${formatCount(p.objectsWritten)}`);
    parts.push(formatElapsed(elapsedSec()));
    return parts.join(" · ");
  };

  const rise = () => orbit.riseProgress();
  const topOffset = () => {
    if (props.syncState()?.status === "error") return 96;
    return Math.round(132 * (1 - rise()));
  };
  const showReport = () => Boolean(props.syncState()?.result) && rise() > 0.01;
  const result = () => props.syncState()?.result;
  const fileCounts = () => result()?.counts;

  return (
    <Page colors={props.colors} top={10} gutter={STORE_GUTTER}>
      <View class="flex-col" style={{ gap: 14 }}>
        <View style={{ paddingTop: topOffset() }}>
          <ConnectHero
            colors={props.colors}
            appIcon={props.appIcon}
            badge={props.badge}
            testID="huawei-connect-hero"
            mode={heroMode}
            subtitle={heroSubtitle}
            controller={orbit}
          />
        </View>

        {isRunning() ? (
          <View class="w-full flex-col items-center" style={{ paddingTop: 4, gap: 10 }}>
            <View testID="oauth-sync-progress" class="w-full" style={{ maxWidth: 340 }}>
              <ProgressBar colors={props.colors} percent={progressPct()} />
            </View>
            <Text style={{ fontSize: 12, color: props.colors.muted, textAlign: "center" }}>
              {isFileMode() ? formatElapsed(elapsedSec()) : progressMeta()}
            </Text>
          </View>
        ) : null}

        {showReport() ? (
          <View
            testID="oauth-sync-report"
            class="flex-col"
            style={{
              gap: 12,
              opacity: rise(),
              transform: [{ translateY: Math.round((1 - rise()) * 16) }],
            }}
          >
            {isFileMode() ? (
              <SettingsSection colors={props.colors}>
                <ReportRow
                  first
                  colors={props.colors}
                  label="Создано / обновлено / пропущено"
                  value={`${formatCount(fileCounts()?.create ?? 0)} / ${formatCount(fileCounts()?.update ?? 0)} / ${formatCount(fileCounts()?.skip ?? 0)}`}
                />
                {(fileCounts()?.conflict ?? 0) > 0 || (fileCounts()?.failed ?? 0) > 0 ? (
                  <ReportRow
                    colors={props.colors}
                    label="Конфликтов / ошибок"
                    value={`${formatCount(fileCounts()?.conflict ?? 0)} / ${formatCount(fileCounts()?.failed ?? 0)}`}
                  />
                ) : null}
                <ReportRow
                  colors={props.colors}
                  label="Время импорта"
                  value={formatDuration(props.syncState()?.durationMs)}
                />
              </SettingsSection>
            ) : (
              <SettingsSection colors={props.colors}>
                <ReportRow
                  first
                  colors={props.colors}
                  label="Потоков синхронизировано"
                  value={formatCount(result()?.streamsSynced ?? 0)}
                />
                <ReportRow
                  colors={props.colors}
                  label="Страниц загружено"
                  value={formatCount(result()?.pagesSynced ?? 0)}
                />
                <ReportRow
                  colors={props.colors}
                  label="Замеров записано"
                  value={formatCount(result()?.metricsWritten ?? 0)}
                />
                <ReportRow
                  colors={props.colors}
                  label="Карточек создано и обновлено"
                  value={formatCount(result()?.objectsWritten ?? 0)}
                />
                <ReportRow
                  colors={props.colors}
                  label="Всего записей обработано"
                  value={formatCount(result()?.recordsCount ?? 0)}
                />
                {(result()?.archivedPending?.length ?? 0) > 0 ? (
                  <ReportRow
                    colors={props.colors}
                    label="Ожидают прогрева в Huawei"
                    value={formatCount(result()?.archivedPending?.length ?? 0)}
                  />
                ) : null}
                <ReportRow
                  colors={props.colors}
                  label="Время синхронизации"
                  value={formatDuration(props.syncState()?.durationMs)}
                />
              </SettingsSection>
            )}
          </View>
        ) : null}
      </View>
    </Page>
  );
}
