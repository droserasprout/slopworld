//! A multi-choice filter that starts with everything selected: "all" keeps including values that appear later.
//! Immutable: every change returns a new selection, so holders publish it through a `Value`.

export class FilterSelection<T> {
  constructor(
    readonly allSelected = true,
    /** The explicit choice; meaningful only when not `allSelected`. */
    readonly selected: ReadonlySet<T> = new Set(),
  ) {}

  contains(value: T): boolean {
    return this.allSelected || this.selected.has(value);
  }

  selectAll(): FilterSelection<T> {
    return this.allSelected ? this : new FilterSelection<T>();
  }

  deselectAll(): FilterSelection<T> {
    return new FilterSelection<T>(false);
  }

  toggleAll(): FilterSelection<T> {
    return this.allSelected ? this.deselectAll() : this.selectAll();
  }

  /** Unticking one value from "all" keeps every other listed value. */
  toggle(value: T, values: Iterable<T>): FilterSelection<T> {
    const next = new Set(this.allSelected ? values : this.selected);
    if (!next.delete(value)) next.add(value);
    return new FilterSelection(false, next);
  }
}
