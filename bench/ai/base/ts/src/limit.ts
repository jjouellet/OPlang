import { HttpError } from "./errors.js";

interface Window { count: number; until: number }
const windows = new Map<string, Window>();

setInterval(() => {
  const now = Date.now();
  for (const [key, w] of windows) if (w.until <= now) windows.delete(key);
}, 60_000).unref();

/** Counts one attempt, and refuses when there were already `max` in this window. */
export function attempt(key: string, max: number, minutes: number): void {
  const now = Date.now();
  let w = windows.get(key);
  if (!w || w.until <= now) {
    // Bounded, so that nobody can fill the memory. The oldest entry goes first.
    if (windows.size >= 100_000) windows.delete(windows.keys().next().value!);
    w = { count: 0, until: now + minutes * 60_000 };
    windows.set(key, w);
  }
  if (w.count >= max) throw new HttpError(429, "Too many attempts. Try again later.");
  w.count++;
}

/** Takes back one attempt that turned out to be fine. */
export function undo(key: string): void {
  const w = windows.get(key);
  if (w && w.count > 0) w.count--;
}
