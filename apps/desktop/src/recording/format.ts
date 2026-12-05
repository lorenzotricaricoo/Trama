/** Quietest level the meters show, in dBFS. */
const FLOOR_DB = -60;

/** A level in dBFS (`null`: none measured) as the filled part of a meter, from 0 to 1. */
export function meterFill(db: number | null): number {
  if (db === null || !Number.isFinite(db)) return 0;
  return Math.min(1, Math.max(0, (db - FLOOR_DB) / -FLOOR_DB));
}

/** A duration in whole minutes, at least 1, for meeting metadata. */
export function minutes(ms: number): number {
  return Math.max(1, Math.round(ms / 60_000));
}
