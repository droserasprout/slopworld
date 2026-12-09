import { describe, expect, it } from "vitest";
import { HostAvatarService } from "../src/app/services/hostAvatar";

const file = (type: string, size = 3) => new File([new Uint8Array(size)], "face", { type });

describe("host avatar uploads", () => {
  it("accepts the picture types the daemon recognises, up to 2 MiB", () => {
    for (const type of ["image/png", "image/jpeg", "image/gif", "image/webp"]) {
      expect(HostAvatarService.refusal(file(type))).toBeNull();
    }
    expect(HostAvatarService.refusal(file("image/svg+xml"))).toBe("Use a PNG, JPEG, GIF or WebP picture.");
    expect(HostAvatarService.refusal(file("image/png", 2 * 1024 * 1024 + 1))).toBe("The picture is larger than 2 MiB.");
  });
});
