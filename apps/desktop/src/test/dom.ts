import { waitFor } from '@testing-library/react';
import { expect } from 'vitest';

/** Waits until `element` is visible. */
export async function visible(element: HTMLElement | Promise<HTMLElement>) {
  const found = await element;
  await waitFor(() => expect(found).toBeVisible());
}
