//! A listed session's face, wherever a session is drawn: a worker wears a hard hat in its
//! parent's color, grey for a flow's, so its owner reads the same in every list.

import type { JSX } from "@solidjs/web";
import { useApp } from "../../app/context";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { useValue } from "../reactive";
import { AgentFace } from "./AgentFace";
import { hatOf } from "./face";

export function SessionFace(props: { session: SessionView }): JSX.Element {
  const sessions = useValue(useApp().hub.sessions);
  return <AgentFace seed={props.session.id || props.session.name} hat={hatOf(sessions(), props.session)} />;
}
