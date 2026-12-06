import { constants, createDeflateRaw } from "node:zlib";
import { describe, expect, it } from "vitest";
import { MessageInflater } from "../src/transport/socketDeflate";

/** Segments as the daemon writes them: one raw-deflate stream, a sync flush per message, tail stripped. */
async function segments(messages: Uint8Array[]): Promise<Uint8Array[]> {
  const deflate = createDeflateRaw();
  const chunks: Buffer[] = [];
  deflate.on("data", (chunk: Buffer) => chunks.push(chunk));
  const out: Uint8Array[] = [];
  for (const message of messages) {
    deflate.write(message);
    await new Promise<void>((resolve) => deflate.flush(constants.Z_SYNC_FLUSH, () => resolve()));
    const segment = Buffer.concat(chunks.splice(0));
    expect([...segment.subarray(-4)]).toEqual([0, 0, 0xff, 0xff]);
    out.push(new Uint8Array(segment.subarray(0, -4)));
  }
  return out;
}

const text = (value: string) => new TextEncoder().encode(value);

describe("socket deflate (socket_deflate.rs)", () => {
  it("restores each message of one stream in order, including back-references", async () => {
    const messages = Array.from({ length: 120 }, (_, i) => text(`row ${i % 5} `.repeat(1 + ((i * 37) % 700)) + i));
    const inflater = new MessageInflater();
    const compressed = await segments(messages);
    // Repeated rows compress to a few bytes once the stream has seen them.
    expect(compressed.at(-1)!.length).toBeLessThan(messages.at(-1)!.length / 10);
    for (const [i, segment] of compressed.entries()) expect(inflater.inflate(segment)).toEqual(messages[i]);
  });

  it("restores an empty message", async () => {
    const [segment] = await segments([new Uint8Array()]);
    expect(new MessageInflater().inflate(segment!)).toEqual(new Uint8Array());
  });

  it("rejects a message over the limit and a corrupt segment", async () => {
    const [big] = await segments([text("x".repeat(5000))]);
    expect(() => new MessageInflater(1024).inflate(big!)).toThrow(/exceeds 1024/);
    expect(() => new MessageInflater().inflate(new Uint8Array([0xff, 0xff, 0xff]))).toThrow();
  });
});
