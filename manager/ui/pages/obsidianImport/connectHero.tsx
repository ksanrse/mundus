import { Image, Text, View, cleanup, effect, signal } from "nsh";
import type { ApplicationTheme } from "@/nsh-ui";
import { AppIconPreview } from "@/appIconPicker";
import { darkColors } from "@/kit";
import type { AppIconVariant } from "@/state";
import { ServiceLogo } from "@/serviceLogo";

export type HeroMode = "idle" | "busy" | "done" | "error";

export type ConnectHeroBadge = {
  logoPath?: string;
  fallback: string;
  fallbackColor: string;
  tileBg: string;
  logoSize?: number;
};

const DEFAULT_OBSIDIAN_BADGE: ConnectHeroBadge = {
  logoPath: "manager/ui/assets/connectors/obsidian.svg",
  fallback: "logbook",
  fallbackColor: "#a78bfa",
  tileBg: "#1c1233",
  logoSize: 26,
};

const STAGE_W = 250;
const STAGE_FULL_H = 196;
const STAGE_COMPACT_H = 72;
const MUNDUS_SIZE = 74;
const OBSIDIAN_SIZE = 42;
const ORBIT_RX = 88;
const ORBIT_RY = 46;

// Choreographed completion wave (940 ms total, overlapping handoffs):
// 0..320 ms: Obsidian spirals into Mundus (easeOutQuint — instant response on completion)
// 250..640 ms: Mundus absorbs impact (1.0 -> 1.18 -> 1.0) + accent pulse ring
// 600..940 ms: Stage compacts & Mundus glides up together with report entrance
const ABSORB_MS = 320;
const PULSE_START_MS = 250;
const PULSE_UP_MS = 170;
const PULSE_DOWN_MS = 220;
const PULSE_END_MS = PULSE_START_MS + PULSE_UP_MS + PULSE_DOWN_MS;
const PULSE_RING_MS = 420;
const RISE_START_MS = 600;
const RISE_MS = 340;
const TOTAL_DONE_MS = RISE_START_MS + RISE_MS;

function makeOrbitRingSvg(stroke: string): string {
  return (
    "data:image/svg+xml;utf8," +
    encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 250 196" fill="none">` +
        `<ellipse cx="125" cy="98" rx="88" ry="46" stroke="${stroke}" stroke-width="1.25" stroke-dasharray="5 5"/>` +
        `</svg>`,
    )
  );
}

const ORBIT_RING_DARK_SVG = makeOrbitRingSvg("rgba(255,255,255,0.14)");
const ORBIT_RING_LIGHT_SVG = makeOrbitRingSvg("rgba(20,24,33,0.15)");

type AnimFrame = {
  theta: number;
  doneElapsed: number;
  absorbStartTheta: number;
  settling: boolean;
};

const clamp01 = (v: number) => Math.max(0, Math.min(1, v));
// Strong UI ease-out (matches cubic-bezier(0.23, 1, 0.32, 1) deceleration profile).
const easeOutQuint = (t: number) => 1 - Math.pow(1 - t, 5);
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);

export function createOrbitController() {
  const frame = signal<AnimFrame>({
    theta: -0.6,
    doneElapsed: 0,
    absorbStartTheta: -0.6,
    settling: false,
  });

  const riseProgress = () => {
    const f = frame();
    if (!f.settling) return 0;
    return easeOutQuint(clamp01((f.doneElapsed - RISE_START_MS) / RISE_MS));
  };

  const settled = () => {
    const f = frame();
    return f.settling && f.doneElapsed >= TOTAL_DONE_MS;
  };

  return { frame, riseProgress, settled };
}

/**
 * Orbital import animation:
 * 1. While importing: Mundus icon centered, Obsidian orbits around it along a 3D arc.
 * 2. On completion: Obsidian spirals into Mundus, Mundus pulses up and back down.
 * 3. After the pulse: Mundus glides upward as the import report rises into view.
 */
export function ConnectHero(props: {
  colors: ApplicationTheme;
  appIcon: () => AppIconVariant;
  mode: () => HeroMode;
  subtitle: () => string;
  controller: ReturnType<typeof createOrbitController>;
  badge?: ConnectHeroBadge;
  testID?: string;
}) {
  const badge = props.badge ?? DEFAULT_OBSIDIAN_BADGE;
  let latestTheta = -0.6;

  effect(() => {
    const mode = props.mode();
    let raf = 0;
    let alive = true;
    let lastTs = Date.now();
    const doneStartTs = mode === "done" ? lastTs : null;
    let lockedAngle = latestTheta;

    const tick = () => {
      if (!alive) return;
      const now = Date.now();
      const dt = Math.min(0.06, Math.max(0, (now - lastTs) / 1000));
      lastTs = now;

      if (mode === "done") {
        const elapsed = now - (doneStartTs ?? now);
        props.controller.frame.set({
          theta: lockedAngle,
          doneElapsed: elapsed,
          absorbStartTheta: lockedAngle,
          settling: true,
        });
        if (elapsed < TOTAL_DONE_MS + 16) {
          raf = requestAnimationFrame(tick);
        }
        return;
      }

      if (mode === "error") {
        props.controller.frame.set({
          theta: lockedAngle,
          doneElapsed: 0,
          absorbStartTheta: lockedAngle,
          settling: false,
        });
        return;
      }

      const speed = mode === "busy" ? 2.35 : 1.4;
      lockedAngle = (lockedAngle + dt * speed) % (Math.PI * 2);
      latestTheta = lockedAngle;
      props.controller.frame.set({
        theta: lockedAngle,
        doneElapsed: 0,
        absorbStartTheta: lockedAngle,
        settling: false,
      });
      raf = requestAnimationFrame(tick);
    };

    raf = requestAnimationFrame(tick);
    cleanup(() => {
      alive = false;
      if (raf) cancelAnimationFrame(raf);
    });
  });

  const stageHeight = () => {
    const r = props.controller.riseProgress();
    return Math.round(STAGE_FULL_H + (STAGE_COMPACT_H - STAGE_FULL_H) * r);
  };

  const mundusScale = () => {
    const f = props.controller.frame();
    if (!f.settling) {
      return 1 + Math.sin(f.theta * 2) * 0.014;
    }
    const t = f.doneElapsed;
    if (t < PULSE_START_MS) return 1;
    if (t < PULSE_START_MS + PULSE_UP_MS) {
      const p = clamp01((t - PULSE_START_MS) / PULSE_UP_MS);
      return 1 + 0.18 * easeOutCubic(p);
    }
    if (t < PULSE_END_MS) {
      const p = clamp01((t - (PULSE_START_MS + PULSE_UP_MS)) / PULSE_DOWN_MS);
      return 1.18 - 0.18 * easeOutQuint(p);
    }
    const r = props.controller.riseProgress();
    return 1 - 0.24 * r;
  };

  const pulseRing = () => {
    const f = props.controller.frame();
    if (!f.settling) return { opacity: 0, scale: 1 };
    const t = f.doneElapsed - PULSE_START_MS;
    if (t <= 0 || t >= PULSE_RING_MS) return { opacity: 0, scale: 1 };
    const p = clamp01(t / PULSE_RING_MS);
    const eased = easeOutQuint(p);
    return {
      opacity: (1 - eased) * 0.5,
      scale: 0.96 + 0.76 * eased,
    };
  };

  const obsidianPose = () => {
    const f = props.controller.frame();
    if (props.mode() === "error") {
      return { visible: false, x: 0, y: 0, scale: 0.5, opacity: 0, zIndex: 1 };
    }
    if (!f.settling) {
      const x = Math.cos(f.theta) * ORBIT_RX;
      const y = Math.sin(f.theta) * ORBIT_RY;
      const depth = (Math.sin(f.theta) + 1) / 2;
      return {
        visible: true,
        x,
        y,
        scale: 0.84 + 0.22 * depth,
        opacity: 0.68 + 0.32 * depth,
        zIndex: depth >= 0.5 ? 4 : 1,
      };
    }
    if (f.doneElapsed >= ABSORB_MS) {
      return { visible: false, x: 0, y: 0, scale: 0.42, opacity: 0, zIndex: 1 };
    }
    const raw = clamp01(f.doneElapsed / ABSORB_MS);
    const p = easeOutQuint(raw);
    const angle = f.absorbStartTheta + p * 1.25;
    const radius = 1 - p;
    const fade = raw < 0.55 ? 1 : 1 - easeOutCubic((raw - 0.55) / 0.45);
    return {
      visible: true,
      x: Math.cos(angle) * ORBIT_RX * radius,
      y: Math.sin(angle) * ORBIT_RY * radius,
      scale: 0.98 - 0.56 * p,
      opacity: fade,
      zIndex: 4,
    };
  };

  const orbitRingOpacity = () => {
    const f = props.controller.frame();
    if (props.mode() === "error") return 0;
    if (!f.settling) return 0.9;
    return 0.9 * (1 - easeOutCubic(clamp01(f.doneElapsed / 220)));
  };

  const obs = () => obsidianPose();
  const ring = () => pulseRing();
  const h = () => stageHeight();
  const orbitRingSrc = () =>
    darkColors(props.colors) ? ORBIT_RING_DARK_SVG : ORBIT_RING_LIGHT_SVG;

  return (
    <View
      testID={props.testID ?? "obsidian-connect-hero"}
      class="w-full flex-col items-center justify-center"
      style={{ gap: 10 }}
    >
      <View
        class="items-center justify-center"
        style={{
          position: "relative",
          width: STAGE_W,
          height: h(),
        }}
      >
        {orbitRingOpacity() > 0.01 ? (
          <Image
            src={orbitRingSrc()}
            style={{
              position: "absolute",
              left: 0,
              top: (h() - STAGE_FULL_H) / 2,
              width: STAGE_W,
              height: STAGE_FULL_H,
              opacity: orbitRingOpacity(),
              zIndex: 0,
            }}
            accessibilityLabel=""
          />
        ) : null}

        {ring().opacity > 0.01 ? (
          <View
            style={{
              position: "absolute",
              left: (STAGE_W - MUNDUS_SIZE) / 2,
              top: (h() - MUNDUS_SIZE) / 2,
              width: MUNDUS_SIZE,
              height: MUNDUS_SIZE,
              borderRadius: Math.round(MUNDUS_SIZE * 0.28),
              borderWidth: 2,
              borderColor: props.colors.accent,
              opacity: ring().opacity,
              transform: [{ scale: ring().scale }],
              zIndex: 1,
            }}
          />
        ) : null}

        <View
          style={{
            position: "absolute",
            left: (STAGE_W - MUNDUS_SIZE) / 2,
            top: (h() - MUNDUS_SIZE) / 2,
            width: MUNDUS_SIZE,
            height: MUNDUS_SIZE,
            transform: [{ scale: mundusScale() }],
            zIndex: 2,
          }}
        >
          <AppIconPreview variant={props.appIcon()} colors={props.colors} size={MUNDUS_SIZE} />
        </View>

        {obs().visible ? (
          <View
            class="items-center justify-center rounded-[12px]"
            style={{
              position: "absolute",
              left: (STAGE_W - OBSIDIAN_SIZE) / 2,
              top: (h() - OBSIDIAN_SIZE) / 2,
              width: OBSIDIAN_SIZE,
              height: OBSIDIAN_SIZE,
              backgroundColor: badge.tileBg,
              opacity: obs().opacity,
              zIndex: obs().zIndex,
              transform: [{ translateX: obs().x }, { translateY: obs().y }, { scale: obs().scale }],
            }}
          >
            <ServiceLogo
              path={badge.logoPath}
              fallback={badge.fallback}
              fallbackColor={badge.fallbackColor}
              size={badge.logoSize ?? 26}
              radius={6}
            />
          </View>
        ) : null}
      </View>

      {props.subtitle() ? (
        <Text
          style={{
            fontSize: 13,
            lineHeight: 18,
            color: props.mode() === "error" ? props.colors.danger : props.colors.muted,
            textAlign: "center",
          }}
        >
          {props.subtitle()}
        </Text>
      ) : null}
    </View>
  );
}
