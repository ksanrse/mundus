// Measurements, in one place: Hevy writes kilograms or pounds, kilometres or
// miles, and Mundus Core stores kg and metres. The original value and unit travel on
// beside the converted one, so the conversion is never lossy for the reader.

const KG_PER_LB = 0.45359237;
const M_PER_MILE = 1609.344;

export function round(value, digits) {
  const factor = 10 ** digits;
  return Math.round(value * factor) / factor;
}

export function toKilogram(weight) {
  if (weight === null) return null;
  const kg = weight.unit === "lb" ? weight.value * KG_PER_LB : weight.value;
  return round(kg, 3);
}

export function toMetres(distance) {
  if (distance === null) return null;
  const metres =
    distance.unit === "mi"
      ? distance.value * M_PER_MILE
      : distance.unit === "m"
        ? distance.value
        : distance.value * 1000;
  return round(metres, 2);
}
