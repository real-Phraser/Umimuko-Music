import { describe, expect, it, vi } from "vitest";
import { introState } from "../utils/introState";

describe("introState", () => {
  it("tracks active and heroPending flags and notifies subscribers only on changes", () => {
    const listener = vi.fn();
    const unsub = introState.subscribe(listener);

    introState.setActive(true);
    expect(introState.active).toBe(true);
    expect(listener).toHaveBeenCalledTimes(1);

    // Setting same value should be a no-op
    introState.setActive(true);
    expect(listener).toHaveBeenCalledTimes(1);

    introState.setHeroPending(false);
    expect(introState.heroPending).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);

    introState.setHeroPending(false);
    expect(listener).toHaveBeenCalledTimes(2);

    unsub();
    introState.setActive(false);
    introState.setHeroPending(true);
    expect(listener).toHaveBeenCalledTimes(2);
  });

  it("records and queries played entrance keys", () => {
    expect(introState.hasPlayedEntrance("home:hero")).toBe(false);
    introState.markEntrancePlayed("home:hero");
    expect(introState.hasPlayedEntrance("home:hero")).toBe(true);
  });

  it("supports multiple independent subscribers and idempotent markEntrancePlayed", () => {
    const a = vi.fn();
    const b = vi.fn();
    const unsubA = introState.subscribe(a);
    const unsubB = introState.subscribe(b);

    introState.setActive(!introState.active);
    expect(a).toHaveBeenCalledTimes(1);
    expect(b).toHaveBeenCalledTimes(1);

    introState.markEntrancePlayed("home:section:1");
    introState.markEntrancePlayed("home:section:1");
    expect(introState.hasPlayedEntrance("home:section:1")).toBe(true);

    unsubA();
    introState.setHeroPending(!introState.heroPending);
    expect(a).toHaveBeenCalledTimes(1);
    expect(b).toHaveBeenCalledTimes(2);
    unsubB();
  });
});
