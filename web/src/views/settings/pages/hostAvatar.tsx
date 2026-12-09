//! General › Avatar: the picture boards and conversations show for you.

import { createSignal, onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import { AVATAR_TYPES } from "../../../app/services/hostAvatar";
import { describeError } from "../../../protocol/wire";
import { HostFace } from "../../../ui/faces/HostFace";
import { Button, Status } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { Group } from "../controls";

export function HostAvatarSettings() {
  const { hub, services } = useApp();
  const { hostAvatar } = services;
  const avatar = useValue(hostAvatar.avatar.value);
  const status = useValue(hub.status);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  let picker!: HTMLInputElement;
  onSettled(() => hostAvatar.avatar.retain());
  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (failure) {
      setError(describeError(failure));
    } finally {
      setBusy(false);
    }
  };
  const pick = () => {
    const file = picker.files?.[0];
    picker.value = "";
    if (file) void run(() => hostAvatar.upload(file));
  };
  const offline = () => status().kind !== "connected";
  return (
    <Group title="Avatar" scope="daemon">
      <div class="settings-actions host-avatar">
        <HostFace fallback={<span class="muted">No picture</span>} />
        <Button disabled={busy() || offline()} onClick={() => picker.click()}>
          Upload…
        </Button>
        <Show when={avatar()?.uploaded}>
          <Button disabled={busy() || offline()} onClick={() => void run(() => hostAvatar.remove())}>
            Remove upload
          </Button>
        </Show>
        <input ref={picker} type="file" accept={AVATAR_TYPES.join(",")} hidden onChange={pick} />
      </div>
      <small class="field-hint">
        Shown for you on boards and in conversations. Without an upload, the daemon host's own picture is used: the
        first of /var/lib/AccountsService/icons/$USER, ~/.face.icon and ~/.face. PNG, JPEG, GIF or WebP, up to 2 MiB.
      </small>
      <Status busy={busy()} error={error()} />
    </Group>
  );
}
