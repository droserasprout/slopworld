//! The host's picture (`HostAvatarService`), or `fallback` while there is none.
//! Sized like `AgentFace` by the caller's CSS for `.agent-face`.

import type { JSX } from "@solidjs/web";
import { onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../reactive";
import "./faces.css";

export function HostFace(props: { fallback: JSX.Element; class?: string }): JSX.Element {
  const { hostAvatar } = useApp().services;
  const url = useValue(hostAvatar.url);
  onSettled(() => hostAvatar.avatar.retain());
  return (
    <Show when={url()} fallback={props.fallback}>
      {(src) => <img class={["agent-face", "host-face", props.class]} src={src()} alt="" />}
    </Show>
  );
}
