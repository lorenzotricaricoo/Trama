/**
 * Lists every value of a union of the generated bindings (`src/bindings.ts`), for the
 * interface to go through them (a menu, the templated message ids):
 *
 * ```ts
 * export const THEMES = allValues<Theme>()(['system', 'light', 'dark']);
 * ```
 *
 * The list fails to compile when it misses a value of the union or has one that is not in
 * it, so it follows the Rust code it comes from.
 */
export function allValues<T extends string>() {
  return <const L extends readonly T[]>(
    values: L &
      ([Exclude<T, L[number]>] extends [never] ? unknown : { missing: Exclude<T, L[number]> }),
  ): L => values;
}
