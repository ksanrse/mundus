import { Image, Text, View, cleanup, effect, signal } from "nsh";
import type { ApplicationTheme } from "@/nsh-ui";
import { AppIconPreview } from "@/appIconPicker";
import type { AppIconVariant } from "@/state";
import { ServiceLogo } from "@/serviceLogo";

export type HeroMode = "idle" | "busy" | "done" | "error";

const STAGE_W = 250;
const STAGE_FULL_H = 196;
const STAGE_COMPACT_H = 72;
const MUNDUS_SIZE = 74;
const OBSIDIAN_SIZE = 42;
const ORBIT_RX = 88;
const ORBIT_RY = 46;

const ABSORB_MS = 400;
const PULSE_START_MS = 300;
const PULSE_UP_MS = 230;
const PULSE_DOWN_MS = 310;
const RISE_START_MS = 840;
const RISE_MS = 480;
const TOTAL_DONE_MS = RISE_START_MS + RISE_MS;

const ORBIT_RING_SVG =
  "data:image/svg+xml;utf8," +
  encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 250 196" fill="none">` +
      `<ellipse cx="125" cy="98" rx="88" ry="46" stroke="rgba(255,255,255,0.12)" stroke-width="1.25" stroke-dasharray="5 5"/>` +
      `</svg>`,
  );

type AnimFrame = {
  theta: number;
  doneElapsed: number;
  absorbStartTheta: number;
  settling: boolean;
};

const clamp01 = (v: number) => Math.max(0, Math.min(1, v));
const easeInCubic = (t: number) => t * t * t;
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);
const easeInOutCubic = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
const easeOutBack = (t: number) => {
  const c1 = 1.70158;
  const c3 = c1 + 1;
  return 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2);
};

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
    return easeOutCubic(clamp01((f.doneElapsed - RISE_START_MS) / RISE_MS));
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
}) {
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
      return 1 + Math.sin(f.theta * 2) * 0.018;
    }
    const t = f.doneElapsed;
    if (t < PULSE_START_MS) return 1;
    if (t < PULSE_START_MS + PULSE_UP_MS) {
      const p = clamp01((t - PULSE_START_MS) / PULSE_UP_MS);
      return 1 + 0.25 * easeOutBack(p);
    }
    if (t < RISE_START_MS) {
      const p = clamp01((t - (PULSE_START_MS + PULSE_UP_MS)) / PULSE_DOWN_MS);
      return 1.25 - 0.25 * easeInOutCubic(p);
    }
    const r = props.controller.riseProgress();
    return 1 - 0.24 * r;
  };

  const pulseRing = () => {
    const f = props.controller.frame();
    if (!f.settling) return { opacity: 0, scale: 1 };
    const t = f.doneElapsed - PULSE_START_MS;
    if (t <= 0 || t >= 560) return { opacity: 0, scale: 1 };
    const p = clamp01(t / 560);
    return {
      opacity: (1 - easeOutCubic(p)) * 0.55,
      scale: 0.95 + 0.85 * easeOutCubic(p),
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
        scale: 0.82 + 0.24 * depth,
        opacity: 0.65 + 0.35 * depth,
        zIndex: depth >= 0.5 ? 4 : 1,
      };
    }
    if (f.doneElapsed >= ABSORB_MS) {
      return { visible: false, x: 0, y: 0, scale: 0.15, opacity: 0, zIndex: 1 };
    }
    const p = easeInCubic(clamp01(f.doneElapsed / ABSORB_MS));
    const angle = f.absorbStartTheta + p * 1.45;
    const radius = 1 - p;
    return {
      visible: true,
      x: Math.cos(angle) * ORBIT_RX * radius,
      y: Math.sin(angle) * ORBIT_RY * radius,
      scale: 0.98 * (1 - 0.78 * p),
      opacity: 1 - p,
      zIndex: 4,
    };
  };

  const orbitRingOpacity = () => {
    const f = props.controller.frame();
    if (props.mode() === "error") return 0;
    if (!f.settling) return 0.9;
    return 0.9 * (1 - easeOutCubic(clamp01(f.doneElapsed / 280)));
  };

  const obs = () => obsidianPose();
  const ring = () => pulseRing();
  const h = () => stageHeight();

  return (
    <View
      testID="obsidian-connect-hero"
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
            src={ORBIT_RING_SVG}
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
              borderColor: "#ff961f",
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
              backgroundColor: "#1c1233",
              opacity: obs().opacity,
              zIndex: obs().zIndex,
              transform: [{ translateX: obs().x }, { translateY: obs().y }, { scale: obs().scale }],
            }}
          >
            <ServiceLogo
              path="manager/ui/assets/connectors/obsidian.svg"
              fallback="logbook"
              fallbackColor="#a78bfa"
              size={26}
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
