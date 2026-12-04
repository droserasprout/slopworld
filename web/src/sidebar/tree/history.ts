//! Sidebar view history (mod `SidebarViewHistory`): Back and Forward move through the
//! locations actually visited; each tab also keeps its latest target for Ctrl+tab key.
//! A location names a tab and, when it has one, the pane it showed (view and props),
//! so it survives pane and row rebuilds.

export interface ViewLocation {
  /** Sidebar tab id, or "agents" for the always-on tree. */
  readonly tab: string;
  readonly view?: string;
  readonly props?: Readonly<Record<string, string>>;
}

const MAX_ENTRIES = 64;

export function sameLocation(a: ViewLocation, b: ViewLocation): boolean {
  if (a.tab !== b.tab || a.view !== b.view) return false;
  const left = a.props ?? {};
  const right = b.props ?? {};
  const keys = Object.keys(left);
  return keys.length === Object.keys(right).length && keys.every((key) => left[key] === right[key]);
}

export class ViewHistory {
  #back: ViewLocation[] = [];
  #forward: ViewLocation[] = [];
  #last = new Map<string, ViewLocation>();
  #current: ViewLocation | undefined;

  get canBack(): boolean { return this.#back.length > 0; }
  get canForward(): boolean { return this.#forward.length > 0; }
  get current(): ViewLocation | undefined { return this.#current; }

  /** Reselecting the visible tab is a refresh, not a new location. */
  visitTab(tab: string): void {
    if (this.#current?.tab === tab) return;
    this.visit({ tab });
  }

  visit(location: ViewLocation): void {
    if (this.#current && sameLocation(this.#current, location)) return;
    if (this.#current) push(this.#back, this.#current);
    this.#settle(location);
    this.#forward = [];
  }

  last(tab: string): ViewLocation | undefined {
    return this.#last.get(tab);
  }

  back(): ViewLocation | undefined {
    const location = this.#back.pop();
    if (!location) return;
    if (this.#current) push(this.#forward, this.#current);
    this.#settle(location);
    return location;
  }

  forward(): ViewLocation | undefined {
    const location = this.#forward.pop();
    if (!location) return;
    if (this.#current) push(this.#back, this.#current);
    this.#settle(location);
    return location;
  }

  #settle(location: ViewLocation): void {
    this.#current = location;
    if (location.view) this.#last.set(location.tab, location);
  }
}

function push(stack: ViewLocation[], location: ViewLocation): void {
  stack.push(location);
  if (stack.length > MAX_ENTRIES) stack.shift();
}
