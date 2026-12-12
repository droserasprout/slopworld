//! Settings search: each page lists what it shows, and the query ranks those entries.
//!
//! A page's `search` names its group titles and setting labels exactly as rendered, so a
//! result can find its row on the page. The settings e2e test fails when a rendered title
//! or label is missing from its page's list.

/** A group title, or a setting label inside `group`. */
export interface SearchEntry {
  readonly label: string;
  readonly group?: string;
  /** Other words that should find this entry. */
  readonly keywords?: readonly string[];
}

export interface SearchResult<Page extends string = string> {
  readonly page: Page;
  readonly label: string;
  /** The heading or row to land on; none for a page itself. */
  readonly target?: string;
  /** Where the entry lives: "Appearance › Interface › Color". */
  readonly path: string;
}

export interface SearchablePage<Page extends string = string> {
  readonly id: Page;
  readonly label: string;
  readonly parent?: Page;
  readonly component?: unknown;
  readonly search?: readonly SearchEntry[];
}

const fold = (text: string) => text.toLocaleLowerCase().normalize("NFKD").replace(/\p{M}/gu, "");

/** 0 when `text` misses `token`; higher for a match at the start, then at a word start. */
function score(text: string, token: string): number {
  const at = fold(text).indexOf(token);
  if (at < 0) return 0;
  if (at === 0) return 3;
  return /[\p{L}\p{N}]/u.test(text[at - 1] ?? "") ? 1 : 2;
}

/** Every page and entry, each with its path. Pages without a component are only groups. */
export function searchIndex<Page extends string>(
  pages: readonly SearchablePage<Page>[],
): (SearchResult<Page> & { readonly terms: readonly string[] })[] {
  const out: (SearchResult<Page> & { terms: string[] })[] = [];
  for (const page of pages) {
    if (!page.component) continue;
    const parent = page.parent ? pages.find((entry) => entry.id === page.parent)?.label : undefined;
    const pagePath = parent ? `${parent} › ${page.label}` : page.label;
    out.push({ page: page.id, label: page.label, path: parent ?? "Settings", terms: parent ? [parent] : [] });
    for (const entry of page.search ?? []) {
      out.push({
        page: page.id,
        label: entry.label,
        target: entry.label,
        path: entry.group ? `${pagePath} › ${entry.group}` : pagePath,
        terms: [
          ...(parent ? [parent] : []),
          page.label,
          ...(entry.group ? [entry.group] : []),
          ...(entry.keywords ?? []),
        ],
      });
    }
  }
  return out;
}

/**
 * Entries where every word of `query` matches the label, the path or a keyword; best
 * first. A label match outranks a path or keyword match, and a prefix outranks the rest.
 */
export function searchSettings<Page extends string>(
  pages: readonly SearchablePage<Page>[],
  query: string,
  limit = 50,
): SearchResult<Page>[] {
  const tokens = fold(query).split(/\s+/).filter(Boolean);
  if (!tokens.length) return [];
  const ranked: { result: SearchResult<Page>; rank: number; order: number }[] = [];
  searchIndex(pages).forEach(({ terms, ...result }, order) => {
    let rank = 0;
    for (const token of tokens) {
      const best = Math.max(score(result.label, token) * 10, ...terms.map((term) => score(term, token)));
      if (!best) return;
      rank += best;
    }
    ranked.push({ result, rank, order });
  });
  ranked.sort((a, b) => b.rank - a.rank || a.order - b.order);
  return ranked.slice(0, limit).map(({ result }) => result);
}

/** The heading or row label on a rendered page that `label` names. */
export function findTarget(root: ParentNode, label: string): HTMLElement | undefined {
  const want = label.trim();
  for (const node of root.querySelectorAll<HTMLElement>(targetSelector)) {
    if (labelText(node) === want) return (node.closest<HTMLElement>(".form-row") ?? node) as HTMLElement;
  }
  return undefined;
}

/** What search can land on: group headings and form row labels. */
const targetSelector = "h3, .form-row-label";

/** A label's own text, without what `labelExtra` adds (help buttons and the like). */
function labelText(node: Element): string {
  let text = "";
  for (const child of node.childNodes) if (child.nodeType === 3) text += child.textContent;
  return (text.trim() || node.textContent?.trim()) ?? "";
}
