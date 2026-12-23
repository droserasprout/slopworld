// A touch leaves `:hover` on what it last tapped, so every hover style applies only where the
// pointer can hover. The build moves them into `@media (hover: hover)`; stylesheets write `:hover`.

/** The parts of PostCSS (bundled with Vite) used here. */
interface CssRule {
  selectors: string[];
  parent?: { type: string; name?: string; params?: string };
  clone(changes: { selectors: string[] }): CssRule;
  after(node: unknown): unknown;
  remove(): unknown;
}
interface CssHelpers {
  AtRule: new (options: { name: string; params: string; nodes: CssRule[] }) => unknown;
}

/** The selector without its hover case, or undefined when it has no other. */
function withoutHover(selector: string): string | undefined {
  const rest = selector.replace(/(:is\((?:[^()]|\([^()]*\))*?):hover,\s*/g, "$1");
  return rest.includes(":hover") ? undefined : rest;
}

export function hoverStyles() {
  return {
    postcssPlugin: "slopworld-hover",
    Rule(rule: CssRule, { AtRule }: CssHelpers): void {
      const parent = rule.parent;
      if (parent?.type === "atrule" && parent.params?.includes("hover: hover")) return;
      const hovering = rule.selectors.filter((selector) => selector.includes(":hover"));
      if (hovering.length === 0) return;
      rule.after(new AtRule({ name: "media", params: "(hover: hover)", nodes: [rule.clone({ selectors: hovering })] }));
      const rest = rule.selectors.map(withoutHover).filter((selector) => selector !== undefined);
      if (rest.length > 0) rule.selectors = rest;
      else rule.remove();
    },
  };
}
