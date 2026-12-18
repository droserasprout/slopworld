//! In-page stand-in for `slopd`, used only by the landing-page demo entry.
//!
//! It implements the same `Transport` the browser and Tauri shells do, so the real hub,
//! services and views run unchanged. Routes it has no canned reply for answer with an
//! empty reply of the right type. `world.ts` owns the canned data; `scenes.ts` drives it.

import { create, type DescMessage, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { routes } from "../protocol/gen/routes";
import { ClientMessageSchema, EventSchema, type ScreenViewSchema } from "../protocol/gen/slopworld_pb";
import {
  DaemonHttpError,
  type DaemonSocket,
  type HttpMethod,
  type SocketHandlers,
  type Transport,
} from "../transport/types";

export type EventPayload = MessageInitShape<typeof EventSchema>["payload"];
type RouteName = keyof typeof routes;

interface Call {
  method: HttpMethod;
  params: Record<string, string>;
  query: URLSearchParams;
  /** The decoded request message. */
  request: Record<string, unknown>;
  /** The agent the request acts for; "host" for the operator. */
  caller: string;
}
/** A canned reply: the init object for the route's reply message. */
type Reply = (call: Call) => Record<string, unknown> | undefined;
/** Keys a visitor typed into a terminal: tmux key names, or text when `literal`. */
type Input = (keys: readonly string[], literal: boolean) => void;

interface CompiledRoute {
  name: RouteName;
  pattern: RegExp;
  keys: string[];
  methods: Partial<Record<HttpMethod, readonly [DescMessage, DescMessage]>>;
}

const compiled: CompiledRoute[] = Object.entries(routes).map(([name, route]) => {
  const keys: string[] = [];
  const source = route.path.replace(/:([a-zA-Z]+)/g, (_, key: string) => {
    keys.push(key);
    return "([^/]+)";
  });
  return {
    name: name as RouteName,
    pattern: new RegExp(`^${source}$`),
    keys,
    methods: route as unknown as CompiledRoute["methods"],
  };
});

/** One styled run of terminal text; `sgr` is an SGR parameter string such as "32" or "1;38;5;214". */
export type Run = string | [sgr: string, text: string];

/** Rows pinned under the scrolling text, as a full-screen program draws its input box. */
export type Footer = (cols: number) => { lines: Run[][]; cursor?: [row: number, col: number] };

/** A line of styled text. With `hang` it breaks at spaces and indents what follows by that much. */
type Line = Run[] & { hang?: number };

/** Wrap styled lines into rows of at most `cols` cells, each an SGR-escaped string. */
function wrap(lines: readonly Line[], cols: number): { rows: string[]; lastWidth: number } {
  const rows: string[] = [];
  let lastWidth = 0;
  for (const line of lines) {
    const cells: (readonly [sgr: string, ch: string])[] = [];
    for (const run of line) {
      const [sgr, text] = typeof run === "string" ? ["", run] : run;
      for (const ch of text) cells.push([sgr, ch]);
    }
    let start = 0;
    let indent = 0;
    const row = (end: number) => {
      const text = cells.slice(start, end).map(([sgr, ch]) => (sgr ? `\x1b[${sgr}m${ch}\x1b[0m` : ch));
      rows.push(" ".repeat(indent) + text.join(""));
      lastWidth = indent + end - start;
    };
    while (cells.length - start > cols - indent) {
      const end = start + cols - indent;
      let space = line.hang === undefined ? start : end;
      while (space > start && cells[space]?.[1] !== " ") space--;
      row(space > start ? space : end);
      start = space > start ? space + 1 : end;
      indent = Math.min(line.hang ?? 0, cols - 1);
    }
    row(cells.length);
  }
  return { rows, lastWidth };
}

/** Rows a terminal keeps above its screen, as a real one keeps scrollback. */
const HISTORY = 2000;

/** A terminal the demo writes to: scrolling text over an optional pinned footer,
 * rendered into `ScreenView` rows, with the rows that scrolled off kept as history. */
class Terminal {
  cols = 100;
  rows = 30;
  seq = 0;
  title = "";
  footer: Footer | null = null;
  /** Completed lines, oldest first; the last entry is the line being written. */
  readonly lines: Line[] = [[]];
  /** Wrapped rows above the screen. Like a real terminal's, they only grow until a clear:
   * a footer that shrinks leaves blank rows instead of pulling history back down. */
  #top = 0;
  #topCols = 0;
  /** Rows scrolled off that are no longer kept: trimmed from history or cleared away. */
  #gone = 0;

  /** Finished lines never change, so their rows are kept per width; only the line being written is wrapped again. */
  readonly #wrapped = new WeakMap<Line, { cols: number; rows: string[] }>();
  #wrap(body: readonly Line[]): { rows: string[]; lastWidth: number } {
    const rows: string[] = [];
    let lastWidth = 0;
    body.forEach((line, i) => {
      if (i === this.lines.length - 1) {
        const fresh = wrap([line], this.cols);
        rows.push(...fresh.rows);
        lastWidth = fresh.lastWidth;
        return;
      }
      let kept = this.#wrapped.get(line);
      if (kept?.cols !== this.cols) {
        kept = { cols: this.cols, rows: wrap([line], this.cols).rows };
        this.#wrapped.set(line, kept);
      }
      for (const row of kept.rows) rows.push(row);
      lastWidth = 0;
    });
    return { rows, lastWidth };
  }

  #layout(): {
    foot: ReturnType<Footer> | undefined;
    rows: string[];
    lastWidth: number;
    visible: string[];
    screen: string[];
  } {
    const foot = this.footer?.(this.cols);
    const footRows = foot ? foot.lines.flatMap((line) => wrap([line], this.cols).rows.slice(0, 1)) : [];
    // Under a footer the line being written is not shown until it has text.
    const body = foot && this.lines.at(-1)?.length === 0 ? this.lines.slice(0, -1) : this.lines;
    const { rows, lastWidth } = this.#wrap(body);
    const room = Math.max(this.rows - footRows.length, 0);
    // A new width rewraps everything; the client starts its history over then too.
    if (this.#topCols !== this.cols) {
      this.#topCols = this.cols;
      this.#top = 0;
    }
    this.#top = Math.min(Math.max(this.#top, rows.length - room), rows.length);
    if (this.#top > HISTORY + 200) {
      let dropped = 0;
      let count = 0;
      while (this.#top - dropped > HISTORY && count < this.lines.length - 1) {
        dropped += wrap([this.lines[count]!], this.cols).rows.length;
        count++;
      }
      this.lines.splice(0, count);
      this.#top -= dropped;
      this.#gone += dropped;
      return this.#layout();
    }
    const visible = rows.slice(this.#top, this.#top + room);
    const screen = [...visible, ...footRows].slice(0, this.rows);
    return { foot, rows, lastWidth, visible, screen };
  }

  /** Forget everything written, history included. */
  clear(): void {
    this.#gone += this.#top;
    this.#top = 0;
    this.lines.length = 0;
    this.lines.push([]);
  }

  /** The live screen, or with `off` the screen scrolled that many rows back into history. */
  frame(name: string, off = 0, requestId = 0n): MessageInitShape<typeof ScreenViewSchema> {
    const { foot, rows, lastWidth, visible, screen } = this.#layout();
    const history = Math.min(this.#top, HISTORY);
    const back = Math.min(off, history);
    const shown = back ? [...rows.slice(this.#top - back, this.#top), ...screen].slice(0, this.rows) : screen;
    const lines = [...shown, ...Array<string>(this.rows - shown.length).fill("")];
    const [cy, cx] = foot?.cursor
      ? [visible.length + foot.cursor[0], foot.cursor[1]]
      : [Math.max(visible.length - 1, 0), lastWidth];
    return {
      name,
      seq: BigInt(back ? this.seq : ++this.seq),
      cols: this.cols,
      rows: this.rows,
      cx: Math.min(cx, this.cols - 1),
      cy: Math.min(cy, this.rows - 1),
      off: back,
      history,
      scrolled: BigInt(this.#gone + this.#top),
      requestId,
      title: this.title,
      lines,
    };
  }
}

export class DemoDaemon implements Transport {
  readonly kind = "browser";
  readonly replies = new Map<RouteName, Reply>();
  readonly #changes = new Map<RouteName, Reply>();
  readonly #inputs = new Map<string, Input>();
  /** Events every new socket receives first, as the real daemon sends its catalog. */
  greeting: () => EventPayload[] = () => [];
  #handlers: SocketHandlers | null = null;
  readonly #terminals = new Map<string, Terminal>();
  readonly #subscribed = new Set<string>();
  /** Called when the client dismisses notifications: by id, and all of `session` when given. */
  dismissed: (ids: readonly bigint[], session?: string) => void = () => undefined;

  /** Answer reads of `name`. */
  on(name: RouteName, reply: Reply): void {
    this.replies.set(name, reply);
  }

  /** Answer every other method of `name`. A request nothing answers is refused. */
  change(name: RouteName, reply: Reply): void {
    this.#changes.set(name, reply);
  }

  /** Receive what a visitor types into terminal `name`. */
  input(name: string, input: Input): void {
    this.#inputs.set(this.#current(name), input);
  }

  /** Earlier names of renamed sessions, and the name each goes by now. A script keeps
   * writing to the name it started with, so its output follows the rename. */
  readonly #renamed = new Map<string, string>();

  #current(name: string): string {
    let current = name;
    for (let hops = 0; this.#renamed.has(current) && hops < 64; hops++) current = this.#renamed.get(current)!;
    return current;
  }

  /** Whether a script still writes to `name` under a session renamed away from it. */
  renamedFrom(name: string): boolean {
    return this.#renamed.has(name);
  }

  /** Session `from` is now `to`: its terminal and its input go with it. */
  rename(from: string, to: string): void {
    this.#move(from, to);
    this.#renamed.delete(to);
    this.#renamed.set(from, to);
  }

  /** A removed session: its terminal, its input and the names that led to it go. */
  forget(name: string): void {
    const current = this.#current(name);
    for (const [from, to] of [...this.#renamed]) if (this.#current(to) === current) this.#renamed.delete(from);
    this.#terminals.delete(current);
    this.#inputs.delete(current);
  }

  /** Every terminal empty, every input and rename forgotten, as a replay starts over; open
   * terminals show the empty screen until the scenes draw them again. */
  reset(): void {
    this.#terminals.clear();
    this.#inputs.clear();
    this.#renamed.clear();
    for (const name of this.#subscribed) this.#draw(name);
  }

  #move(from: string, to: string): void {
    for (const map of [this.#terminals, this.#inputs] as Map<string, unknown>[]) {
      if (map.has(from)) map.set(to, map.get(from));
      map.delete(from);
    }
    this.#subscribed.delete(from);
    this.#dirty.delete(from);
  }

  async http(
    method: HttpMethod,
    path: string,
    body?: Uint8Array,
    _keepalive?: boolean,
    caller?: string,
  ): Promise<Uint8Array> {
    const [pathname = "", search = ""] = path.split("?");
    for (const route of compiled) {
      const match = route.pattern.exec(pathname);
      const schemas = route.methods[method];
      if (!match || !schemas) continue;
      const params = Object.fromEntries(route.keys.map((key, i) => [key, decodeURIComponent(match[i + 1] ?? "")]));
      const request = body?.length ? (fromBinary(schemas[0], body) as unknown as Record<string, unknown>) : {};
      const call = { method, params, query: new URLSearchParams(search), request, caller: caller || "host" };
      const change = method !== "GET";
      const reply = change ? this.#changes.get(route.name) : this.replies.get(route.name);
      if (change && !reply) {
        throw new DaemonHttpError(501, new Uint8Array(), "This is a demo on canned data: nothing is saved here.");
      }
      return toBinary(schemas[1], create(schemas[1], reply?.(call) ?? {}));
    }
    return new Uint8Array();
  }

  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    this.#handlers = handlers;
    this.#subscribed.clear();
    queueMicrotask(() => {
      for (const payload of this.greeting()) this.emit(payload);
    });
    return {
      send: (bytes) => this.#receive(bytes),
      close: () => {
        if (this.#handlers === handlers) this.#handlers = null;
      },
    };
  }

  emit(payload: EventPayload): void {
    this.#handlers?.message(toBinary(EventSchema, create(EventSchema, { payload })));
  }

  #receive(bytes: Uint8Array): void {
    const { payload } = fromBinary(ClientMessageSchema, bytes);
    const name = payload.case && "name" in payload.value ? (payload.value.name ?? "") : "";
    if (payload.case === "sub") {
      this.#subscribed.add(name);
      this.#show(name);
    } else if (payload.case === "unsub") {
      this.#subscribed.delete(name);
    } else if (payload.case === "resize") {
      const terminal = this.terminal(name);
      terminal.cols = payload.value.cols || terminal.cols;
      terminal.rows = payload.value.rows || terminal.rows;
      this.#show(name);
    } else if (payload.case === "scroll") {
      // Answer after the call returns, as a socket would: the client files the request once sent.
      const { off, requestId } = payload.value;
      queueMicrotask(() => {
        // The capture must not be newer than the last live frame the client has.
        if (this.#dirty.has(name)) this.#show(name);
        if (this.#subscribed.has(name)) {
          this.emit({ case: "screen", value: this.terminal(name).frame(name, off ?? 0, requestId ?? 0n) });
        }
      });
    } else if (payload.case === "redraw") {
      this.#show(name);
    } else if (payload.case === "keys") {
      this.#inputs.get(name)?.(payload.value.keys, !!payload.value.literal);
    } else if (payload.case === "dismiss") {
      this.dismissed(payload.value.ids, payload.value.session);
    } else if (payload.case === "paste") {
      this.#inputs.get(name)?.([payload.value.text ?? ""], true);
    }
  }

  // ---- terminals -------------------------------------------------------------

  terminal(given: string): Terminal {
    const name = this.#current(given);
    let terminal = this.#terminals.get(name);
    if (!terminal) {
      terminal = new Terminal();
      this.#terminals.set(name, terminal);
    }
    return terminal;
  }

  /** Terminals written since their last frame: output goes out at most once a frame, as a
   * real terminal's would, rather than once per character or spinner tick. */
  readonly #dirty = new Set<string>();
  #flushing: ReturnType<typeof setTimeout> | null = null;

  #draw(given: string): void {
    const name = this.#current(given);
    if (!this.#subscribed.has(name)) return;
    this.#dirty.add(name);
    this.#flushing ??= setTimeout(() => {
      this.#flushing = null;
      for (const each of [...this.#dirty]) this.#show(each);
    }, 16);
  }

  /** Send `name`'s screen now. */
  #show(name: string): void {
    this.#dirty.delete(name);
    if (this.#subscribed.has(name)) this.emit({ case: "screen", value: this.terminal(name).frame(name) });
  }

  /** Pin `footer` under the terminal's text, or draw it again after its state changed. */
  foot(name: string, footer?: Footer | null): void {
    if (footer !== undefined) this.terminal(name).footer = footer;
    this.#draw(name);
  }

  /** Finish the current line with `runs` and start a new one. */
  print(name: string, ...runs: Run[]): void {
    const { lines } = this.terminal(name);
    lines[lines.length - 1]!.push(...runs);
    lines.push([]);
    this.#draw(name);
  }

  /** The line being written, replaced whole: text that grows or changes before it is final. */
  draft(name: string, hang: number, ...runs: Run[]): void {
    const { lines } = this.terminal(name);
    lines[lines.length - 1] = Object.assign([...runs], { hang });
    this.#draw(name);
  }

  /** A whole line that breaks at spaces, its later rows indented by `hang`. */
  para(name: string, hang: number, ...runs: Run[]): void {
    this.draft(name, hang, ...runs);
    this.print(name);
  }

  /** Append to the current line without ending it. */
  write(name: string, ...runs: Run[]): void {
    const { lines } = this.terminal(name);
    lines[lines.length - 1]!.push(...runs);
    this.#draw(name);
  }

  /** Drop the last `count` characters of the current line. */
  erase(name: string, count = 1): void {
    const line = this.terminal(name).lines.at(-1)!;
    for (let left = count; left > 0 && line.length; ) {
      const last = line.at(-1)!;
      const text = typeof last === "string" ? last : last[1];
      const kept = [...text].slice(0, -left);
      left -= [...text].length - kept.length;
      if (!kept.length) line.pop();
      else line[line.length - 1] = typeof last === "string" ? kept.join("") : [last[0], kept.join("")];
    }
    this.#draw(name);
  }

  clear(name: string): void {
    this.terminal(name).clear();
    this.#draw(name);
  }
}

/** The font catalog is the one daemon read that bypasses `Transport` (`platform/fonts.ts`):
 * answer it here with "no daemon fonts" so a static host is never asked for it. */
export function answerFontCatalog(): void {
  const real = window.fetch.bind(window);
  window.fetch = (input, init) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    if (new URL(url, location.href).pathname.endsWith("/api/fonts")) {
      return Promise.resolve(Response.json({ faces: [], families: [] }));
    }
    return real(input, init);
  };
}
