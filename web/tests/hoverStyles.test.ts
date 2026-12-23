import { preprocessCSS, resolveConfig } from "vite";
import { expect, test } from "vitest";
import { hoverStyles } from "../hoverStyles";

const compact = (css: string) => css.replace(/\s+/g, "");

async function build(css: string): Promise<string> {
  const config = await resolveConfig(
    { configFile: false, logLevel: "silent", css: { postcss: { plugins: [hoverStyles()] } } },
    "build",
  );
  return compact((await preprocessCSS(css, "/a.css", config)).code);
}

test("a hover rule applies only where the pointer can hover", async () => {
  expect(await build(".a:hover { color: red; }")).toBe(compact("@media (hover: hover) { .a:hover { color: red; } }"));
});

test("other selectors of a hover rule apply everywhere", async () => {
  expect(await build(".a:hover, .a.on { color: red; }")).toBe(
    compact(".a.on { color: red; } @media (hover: hover) { .a:hover { color: red; } }"),
  );
  expect(await build(".a:is(:hover, :focus-visible, :has(:focus-visible)) .b { color: red; }")).toBe(
    compact(
      ".a:is(:focus-visible, :has(:focus-visible)) .b { color: red; } " +
        "@media (hover: hover) { .a:is(:hover, :focus-visible, :has(:focus-visible)) .b { color: red; } }",
    ),
  );
});

test("rules without hover stay as they are", async () => {
  expect(await build(".a { color: red; }")).toBe(compact(".a { color: red; }"));
});
