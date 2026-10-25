// Panel chrome with optional tabs, and the toast stack.

import { store } from "../store";
import { h } from "../util";

export interface TabSpec {
  id: string;
  label: string;
  render: () => HTMLElement;
  /** Called when the tab becomes visible / hidden. */
  onShow?: (visible: boolean) => void;
}

export interface Panel {
  root: HTMLElement;
  body: HTMLElement;
  head: HTMLElement;
  setCount(tabId: string, n: number, error?: boolean): void;
  select(tabId: string): void;
}

export function panel(title: string, tabs: TabSpec[], opts: { flush?: boolean; actions?: HTMLElement[]; className?: string } = {}): Panel {
  const head = h("div", { class: "panel-head" });
  const body = h("div", { class: `panel-body${opts.flush ? " flush" : ""}` });
  const root = h("section", { class: `panel ${opts.className ?? ""}`, "aria-label": title }, head, body);
  const buttons = new Map<string, HTMLButtonElement>();
  const counts = new Map<string, HTMLElement>();
  const views = new Map<string, HTMLElement>();
  let current = "";

  if (tabs.length <= 1) head.append(h("h2", {}, title));
  const tabbar = h("div", { class: "tabs", role: "tablist", "aria-label": title });
  if (tabs.length > 1) head.append(tabbar);
  head.append(h("div", { class: "spacer" }), ...(opts.actions ?? []));

  const select = (id: string) => {
    if (id === current) return;
    const prev = tabs.find((t) => t.id === current);
    prev?.onShow?.(false);
    current = id;
    for (const t of tabs) {
      const b = buttons.get(t.id);
      b?.setAttribute("aria-selected", String(t.id === id));
      let view = views.get(t.id);
      if (t.id === id && !view) {
        view = t.render();
        views.set(t.id, view);
        body.append(view);
      }
      view?.classList.toggle("hidden", t.id !== id);
    }
    tabs.find((t) => t.id === id)?.onShow?.(true);
    try {
      localStorage.setItem(`twin.tab.${title}`, id);
    } catch {
      /* storage unavailable */
    }
  };

  for (const t of tabs) {
    const count = h("span", { class: "count hidden" });
    counts.set(t.id, count);
    const b = h("button", { class: "tab", role: "tab", "aria-selected": "false", onclick: () => select(t.id) }, t.label, count);
    buttons.set(t.id, b);
    tabbar.append(b);
  }
  let initial = tabs[0]?.id ?? "";
  try {
    const saved = localStorage.getItem(`twin.tab.${title}`);
    if (saved && tabs.some((t) => t.id === saved)) initial = saved;
  } catch {
    /* storage unavailable */
  }
  if (initial) select(initial);

  return {
    root,
    body,
    head,
    select,
    setCount(tabId, n, error = false) {
      const c = counts.get(tabId);
      if (!c) return;
      c.textContent = n > 999 ? "999+" : String(n);
      c.classList.toggle("hidden", n === 0);
      c.classList.toggle("err", error);
    },
  };
}

export function toasts(): HTMLElement {
  const root = h("div", { class: "toasts", role: "status" });
  let last = "";
  let lastAt = 0;
  store.on("toast", ({ level, text }) => {
    const now = performance.now();
    if (text === last && now - lastAt < 2000) return;
    last = text;
    lastAt = now;
    const t = h("div", { class: `toast ${level}` }, text);
    root.append(t);
    while (root.children.length > 4) root.firstElementChild?.remove();
    setTimeout(() => t.remove(), level === "error" ? 7000 : 4000);
  });
  return root;
}
