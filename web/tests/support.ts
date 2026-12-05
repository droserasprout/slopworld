import { fromBinary } from "@bufbuild/protobuf";
import { ClientMessageSchema } from "../src/protocol/gen/slopworld_pb";

export { ClientMessageSchema, EventSchema, SessionsReplySchema } from "../src/protocol/gen/slopworld_pb";
export const fromBinaryClient = (bytes: Uint8Array) => fromBinary(ClientMessageSchema, bytes);
