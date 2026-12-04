//! A multi-choice filter that starts with everything selected (mod `FilterSelection`,
//! `LibraryProjectFilter`): "all" keeps including values that appear later.

export class FilterSelection<T> {
  #selected = new Set<T>();
  #all = true;

  get allSelected(): boolean {
    return this.#all;
  }

  /** The explicit choice; meaningful only when not `allSelected`. */
  get selected(): ReadonlySet<T> {
    return this.#selected;
  }

  contains(value: T): boolean {
    return this.#all || this.#selected.has(value);
  }

  selectAll(): void {
    this.#selected.clear();
    this.#all = true;
  }

  deselectAll(): void {
    this.#selected.clear();
    this.#all = false;
  }

  toggleAll(): void {
    if (this.#all) this.deselectAll();
    else this.selectAll();
  }

  /** Unticking one value from "all" keeps every other listed value. */
  toggle(value: T, values: Iterable<T>): void {
    if (this.#all) {
      for (const each of values) this.#selected.add(each);
      this.#all = false;
    }
    if (!this.#selected.delete(value)) this.#selected.add(value);
  }
}
