//! Typed daemon HTTP calls over the generated route table.
//!
//! `gen/routes.ts` pairs every route and method with its Protobuf request and reply
//! schemas. This module fills path parameters, appends the query string, encodes
//! the request and decodes the reply. Transports own credentials and bytes.

import {
  create,
  type DescMessage,
  fromBinary,
  type MessageInitShape,
  type MessageShape,
  toBinary,
} from "@bufbuild/protobuf";
import type { HttpMethod, Transport } from "../transport/types";
import { routes } from "./gen/routes";

type Routes = typeof routes;
export type RouteName = keyof Routes;
export type RouteMethod<R extends RouteName> = Extract<keyof Routes[R], HttpMethod>;

type Pair<R extends RouteName, M extends RouteMethod<R>> = Routes[R][M] extends readonly [
  infer Req extends DescMessage,
  infer Rep extends DescMessage,
]
  ? { request: Req; reply: Rep }
  : never;

export type RequestOf<R extends RouteName, M extends RouteMethod<R>> = MessageInitShape<Pair<R, M>["request"]>;
export type ReplyOf<R extends RouteName, M extends RouteMethod<R>> = MessageShape<Pair<R, M>["reply"]>;

type PathParams<P extends string> = P extends `${string}:${infer Name}/${infer Rest}`
  ? { [K in Name | keyof PathParams<`/${Rest}`>]: string }
  : P extends `${string}:${infer Name}`
    ? { [K in Name]: string }
    : Record<never, never>;

export type QueryValue = string | number | boolean | null | undefined;

export type CallOptions<R extends RouteName, M extends RouteMethod<R>> = {
  body?: RequestOf<R, M>;
  keepalive?: boolean;
  /**
   * The root client's task identity (`x-slop-session`): `host` for its own mailbox, or
   * the agent a worker is spawned for. The daemon refuses root task requests without it.
   */
  caller?: R extends "workers" | "worktreePreview" | "tasks" | "task" | "tasksCancel" | "tasksRemove" | "taskFollowup"
    ? string
    : never;
  query?: Record<string, QueryValue>;
  /** Aborting closes the request; the daemon drops its work with it (browser transport). */
  signal?: AbortSignal;
} & (keyof PathParams<Routes[R]["path"]> extends never
  ? { params?: undefined }
  : { params: PathParams<Routes[R]["path"]> });

/** Fill `:name` segments (URL-encoded) and append defined query values. */
export function routeUrl(path: string, params?: Record<string, string>, query?: Record<string, QueryValue>): string {
  const filled = path.replace(/:([a-z_]+)/g, (_, name: string) => {
    const value = params?.[name];
    if (value === undefined) throw new Error(`missing route parameter ${name} for ${path}`);
    return encodeURIComponent(value);
  });
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(query ?? {})) {
    if (value === undefined || value === null) continue;
    search.append(key, String(value));
  }
  const text = search.toString();
  return text ? `${filled}?${text}` : filled;
}

export async function call<R extends RouteName, M extends RouteMethod<R>>(
  transport: Transport,
  route: R,
  method: M,
  ...[options]: keyof PathParams<Routes[R]["path"]> extends never
    ? [options?: CallOptions<R, M>]
    : [options: CallOptions<R, M>]
): Promise<ReplyOf<R, M>> {
  const entry = routes[route] as unknown as Record<string, readonly [DescMessage, DescMessage]> & { path: string };
  const [requestSchema, replySchema] = entry[method as string]!;
  const url = routeUrl(entry.path, options?.params as Record<string, string> | undefined, options?.query);
  const hasBody = method !== "GET" && requestSchema.typeName !== "slopworld.Empty";
  const body = hasBody ? toBinary(requestSchema, create(requestSchema, (options?.body ?? {}) as never)) : undefined;
  const caller = options?.caller;
  const signal = options?.signal;
  const reply = signal
    ? await transport.http(method as HttpMethod, url, body, options?.keepalive, caller, signal)
    : caller
      ? await transport.http(method as HttpMethod, url, body, options?.keepalive, caller)
      : await transport.http(method as HttpMethod, url, body, options?.keepalive);
  return fromBinary(replySchema, reply) as ReplyOf<R, M>;
}
