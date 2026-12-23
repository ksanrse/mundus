// Hevy writes wall-clock timestamps with no offset in its CSV export and
// RFC 3339 instants with `Z` through its API. Anything without an offset is
// read as UTC, and the raw string is kept in the object content so nothing is
// silently lost (docs/hevy.md).

const INSTANT =
  /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(Z|z|[+-]\d{2}:?\d{2})?)?$/;

function offsetMinutes(raw) {
  if (raw === undefined || raw === "Z" || raw === "z") return 0;
  const sign = raw.startsWith("-") ? -1 : 1;
  const digits = raw.slice(1).replace(":", "");
  const hours = Number(digits.slice(0, 2));
  const minutes = Number(digits.slice(2, 4));
  if (!Number.isFinite(hours) || !Number.isFinite(minutes) || hours > 23 || minutes > 59)
    return null;
  return sign * (hours * 60 + minutes);
}

/**
 * `{ iso, ms }` for a recognised timestamp, `null` for an empty or
 * unrecognised one. A value that reads as a timestamp but is no real calendar
 * day (31 April) is `null` too, so a typo cannot become a workout later.
 */
export function parseHevyInstant(raw) {
  const text = String(raw ?? "").trim();
  if (text === "") return null;
  const named = /^(\d{1,2}) ([A-Za-z]{3}) (\d{4}), (\d{2}:\d{2}(?::\d{2})?)$/.exec(text);
  if (named) {
    const [, day, month, year, time] = named;
    const number =
      "jan feb mar apr may jun jul aug sep oct nov dec".split(" ").indexOf(month.toLowerCase()) + 1;
    if (!number) return null;
    return parseHevyInstant(
      [year, String(number).padStart(2, "0"), day.padStart(2, "0")].join("-") + " " + time,
    );
  }
  const match = INSTANT.exec(text);
  if (!match) return null;
  const [, year, month, day, hour = "0", minute = "0", second = "0", fraction, offset] = match;
  const shift = offsetMinutes(offset);
  if (shift === null) return null;
  const millis = Number((fraction ?? "").padEnd(3, "0").slice(0, 3));
  const wallClock = Date.UTC(
    Number(year),
    Number(month) - 1,
    Number(day),
    Number(hour),
    Number(minute),
    Number(second),
    millis,
  );
  if (!Number.isFinite(wallClock)) return null;
  // The written components must be the day the calendar has: no rollover.
  const wall = new Date(wallClock);
  if (
    wall.getUTCFullYear() !== Number(year) ||
    wall.getUTCMonth() !== Number(month) - 1 ||
    wall.getUTCDate() !== Number(day) ||
    wall.getUTCHours() !== Number(hour) ||
    wall.getUTCMinutes() !== Number(minute)
  ) {
    return null;
  }
  const parsed = new Date(wallClock - shift * 60_000);
  return { iso: parsed.toISOString(), ms: parsed.getTime() };
}
