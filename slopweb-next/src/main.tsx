//! Entry point: pick the shell transport, start the hub, render the app.

import { render } from "@solidjs/web";
import { Hub } from "./hub/hub";
import { selectTransport } from "./transport";
import { App } from "./ui/App";
import "./styles.css";

const hub = new Hub(selectTransport());
hub.start();
(globalThis as { slopHub?: Hub }).slopHub = hub;

render(() => <App hub={hub} />, document.getElementById("root")!);
