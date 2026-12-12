/** The length unit the user reads (the model itself is always in millimetres). */
export const UNITS = ["mm", "in"] as const;
export type Units = (typeof UNITS)[number];

export const MM_PER_INCH = 25.4;

export const isUnits = (v: unknown): v is Units => typeof v === "string" && (UNITS as readonly string[]).includes(v);

/** A length in mm as a number in `units`. */
export const fromMm = (mm: number, units: Units) => (units === "in" ? mm / MM_PER_INCH : mm);

/** A length given in `units` as mm. */
export const toMm = (value: number, units: Units) => (units === "in" ? value * MM_PER_INCH : value);

/** Decimals worth showing for a length: inches need one more than millimetres to say the same thing. */
export const decimals = (units: Units, mmDigits = 2) => (units === "in" ? mmDigits + 1 : mmDigits);

/** A length in mm written in `units` without the unit: "12.70" or "0.500". */
export const lengthText = (mm: number, units: Units, mmDigits = 2) => fromMm(mm, units).toFixed(decimals(units, mmDigits));

/** A length in mm written with its unit: "12.70 mm" or "0.500 in". */
export const lengthWithUnit = (mm: number, units: Units, mmDigits = 2) => `${lengthText(mm, units, mmDigits)} ${units}`;
