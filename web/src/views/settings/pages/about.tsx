//! Credits and third-party licenses. Versions and connection live on General.

import { For } from "solid-js";
import { ExternalLink } from "../../../ui/kit/ExternalLink";
import { type Column, Table } from "../../../ui/kit/Table";
import attributions from "../attributions.json";

const groups = [
  { title: "Rust daemon crates", entries: attributions.daemon },
  { title: "Tauri desktop crates", entries: attributions.desktop },
  { title: "Client runtime packages", entries: attributions.npm },
  { title: "Shipped artwork and fonts", entries: attributions.assets },
  { title: "Tools bundled in the sidecar image", entries: attributions.tools },
] as const;

interface Component {
  name: string;
  version?: string;
  license: string;
  url: string;
}

export function AboutSettings() {
  const external = (label: string, href: string) => <ExternalLink href={href}>{label}</ExternalLink>;
  const columns: readonly Column<Component>[] = [
    { label: "Component", cell: ({ name, url }) => (url ? external(name, url) : name) },
    { label: "Version", width: 100, cell: ({ version }) => version ?? "—" },
    { label: "License", cell: ({ license }) => license },
  ];
  return (
    <>
      <section class="settings-group">
        <h3>{external("SlopWorld", "https://github.com/droserasprout/slopworld")}</h3>
        <p>Created by {external("Lev Gorodetskii", "https://drsr.io/projects")}</p>
        <p>Music by {external("Terry Fail", "https://terryfail.bandcamp.com/")}</p>
      </section>
      <section class="settings-group">
        <h3>Third-party components</h3>
        <For each={groups}>
          {({ title, entries }) => (
            <details class="settings-licenses">
              <summary>
                {title} ({entries.length})
              </summary>
              <Table<Component> rows={entries} columns={columns} />
            </details>
          )}
        </For>
      </section>
    </>
  );
}
