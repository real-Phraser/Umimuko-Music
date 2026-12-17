import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installGlobalRipple } from "../ripple";

interface FakeEl {
  tagName: string;
  disabled: boolean;
  className: string;
  attrs: Map<string, string>;
  style: Record<string, string>;
  children: FakeEl[];
  parent: FakeEl | null;
  listeners: Map<string, Array<() => void>>;
  setAttribute: (k: string, v: string) => void;
  hasAttribute: (k: string) => boolean;
  closest: (selector: string) => FakeEl | null;
  getBoundingClientRect: () => { left: number; top: number; width: number; height: number };
  appendChild: (child: FakeEl) => FakeEl;
  addEventListener: (type: string, cb: () => void) => void;
  remove: () => void;
}

function makeFakeEl(tagName: string, opts?: { disabled?: boolean; noRipple?: boolean }): FakeEl {
  const el: FakeEl = {
    tagName,
    disabled: Boolean(opts?.disabled),
    className: "",
    attrs: new Map(),
    style: {},
    children: [],
    parent: null,
    listeners: new Map(),
    setAttribute(k, v) {
      this.attrs.set(k, v);
    },
    hasAttribute(k) {
      return this.attrs.has(k);
    },
    closest(selector) {
      if (selector.includes("data-no-ripple")) {
        let cur: FakeEl | null = this;
        while (cur) {
          if (cur.hasAttribute("data-no-ripple")) return cur;
          cur = cur.parent;
        }
        return null;
      }
      let cur: FakeEl | null = this;
      while (cur) {
        if (cur.tagName === "BUTTON" && !cur.disabled) return cur;
        if (cur.attrs.get("data-ripple") === "true") return cur;
        cur = cur.parent;
      }
      return null;
    },
    getBoundingClientRect() {
      return { left: 10, top: 20, width: 100, height: 40 };
    },
    appendChild(child) {
      child.parent = this;
      this.children.push(child);
      return child;
    },
    addEventListener(type, cb) {
      const list = this.listeners.get(type) ?? [];
      list.push(cb);
      this.listeners.set(type, list);
    },
    remove() {
      if (this.parent) {
        this.parent.children = this.parent.children.filter((c) => c !== this);
      }
    },
  };
  if (opts?.noRipple) {
    el.setAttribute("data-no-ripple", "true");
  }
  return el;
}

describe("installGlobalRipple", () => {
  let docListeners: Map<string, Array<(e: unknown) => void>>;
  let dataset: Record<string, string>;

  beforeEach(() => {
    docListeners = new Map();
    dataset = {};

    vi.stubGlobal("document", {
      documentElement: { dataset },
      addEventListener: (type: string, cb: (e: unknown) => void) => {
        const list = docListeners.get(type) ?? [];
        list.push(cb);
        docListeners.set(type, list);
      },
      removeEventListener: (type: string, cb: (e: unknown) => void) => {
        const list = docListeners.get(type) ?? [];
        docListeners.set(
          type,
          list.filter((fn) => fn !== cb)
        );
      },
      createElement: (tag: string) => makeFakeEl(tag.toUpperCase()),
    });

    vi.stubGlobal("window", {
      setTimeout: vi.fn(() => 1),
    });

    vi.stubGlobal("getComputedStyle", () => ({
      position: "static",
      overflow: "visible",
    }));
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  function dispatchPointerDown(target: FakeEl, button = 0) {
    for (const cb of docListeners.get("pointerdown") ?? []) {
      cb({ button, clientX: 30, clientY: 35, target });
    }
  }

  it("spawns .m3-ripple-wave on enabled button pointerdown", () => {
    const cleanup = installGlobalRipple();
    const btn = makeFakeEl("BUTTON");
    dispatchPointerDown(btn);

    expect(btn.children).toHaveLength(1);
    expect(btn.children[0].className).toBe("m3-ripple-wave");
    expect(btn.style.position).toBe("relative");
    expect(btn.style.overflow).toBe("hidden");

    cleanup();
    dispatchPointerDown(btn);
    expect(btn.children).toHaveLength(1);
  });

  it("skips disabled buttons and [data-no-ripple] targets", () => {
    const cleanup = installGlobalRipple();
    const disabledBtn = makeFakeEl("BUTTON", { disabled: true });
    const noRippleBtn = makeFakeEl("BUTTON", { noRipple: true });

    dispatchPointerDown(disabledBtn);
    dispatchPointerDown(noRippleBtn);

    expect(disabledBtn.children).toHaveLength(0);
    expect(noRippleBtn.children).toHaveLength(0);
    cleanup();
  });

  it("skips ripple when data-reduce-motion is true", () => {
    dataset.reduceMotion = "true";
    const cleanup = installGlobalRipple();
    const btn = makeFakeEl("BUTTON");

    dispatchPointerDown(btn);
    expect(btn.children).toHaveLength(0);
    cleanup();
  });
});
