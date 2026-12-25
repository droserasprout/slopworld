//! Keeps the landing page still while the demo plays in its frame. `scrollIntoView` scrolls
//! every ancestor, the page around a same-origin frame included, so a client that brings its
//! own row or chip into view would drag the visitor down to the demo.

export function holdOuterPage(): void {
  const outer = window.parent;
  if (outer === window) return;
  const scroll = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (this: Element, arg?: boolean | ScrollIntoViewOptions) {
    const { scrollX: x, scrollY: y } = outer;
    scroll.call(this, arg);
    if (outer.scrollX !== x || outer.scrollY !== y) outer.scrollTo({ left: x, top: y, behavior: "instant" });
  };
}
