//! The host's avatar: the daemon serves an upload from Settings, else the desktop's
//! picture of its user. `url` is a blob URL for it, or null when there is neither.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { HostAvatar } from "../../protocol/gen/slopworld_pb";
import { requireConnection } from "./connection";

/** The daemon refuses larger uploads. */
const AVATAR_LIMIT = 2 * 1024 * 1024;
export const AVATAR_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"] as const;

export class HostAvatarService {
  readonly avatar: Resource<HostAvatar>;
  readonly url = new Value<string | null>(null);

  constructor(readonly hub: Hub) {
    this.avatar = new Resource<HostAvatar>(hub, { load: (hub) => hub.call("hostAvatar", "GET") });
    this.avatar.value.subscribe((avatar) => {
      const previous = this.url.get();
      this.url.set(
        avatar?.data.length ? URL.createObjectURL(new Blob([avatar.data as BlobPart], { type: avatar.mime })) : null,
      );
      if (previous) URL.revokeObjectURL(previous);
    });
  }

  /** Why `file` cannot be uploaded, or null. */
  static refusal(file: File): string | null {
    if (!(AVATAR_TYPES as readonly string[]).includes(file.type)) return "Use a PNG, JPEG, GIF or WebP picture.";
    if (file.size > AVATAR_LIMIT) return "The picture is larger than 2 MiB.";
    return null;
  }

  async upload(file: File): Promise<void> {
    const refused = HostAvatarService.refusal(file);
    if (refused) throw new Error(refused);
    const generation = requireConnection(this.hub);
    const data = new Uint8Array(await file.arrayBuffer());
    const reply = await this.hub.call("hostAvatar", "PUT", { body: { data } });
    requireConnection(this.hub, generation);
    this.avatar.publish(reply);
  }

  /** Drop the upload; the desktop's picture, if any, shows again. */
  async remove(): Promise<void> {
    const generation = requireConnection(this.hub);
    const reply = await this.hub.call("hostAvatar", "DELETE");
    requireConnection(this.hub, generation);
    this.avatar.publish(reply);
  }
}
