//! Keep accepted config, edited fields and in-flight submissions independent.

import { Value } from "../../hub/value";

export type Fields = Readonly<Record<string, string>>;

export class Draft {
  readonly values = new Value<Fields>({});
  readonly conflicts = new Value<readonly string[]>([]);
  readonly saving = new Value(false);
  #base: Fields = {};
  #edits: Fields = {};
  #submission: symbol | undefined;
  #deferred: Fields | undefined;

  load(values: Fields): void {
    if (this.#submission) {
      this.#deferred = values;
      return;
    }
    const conflicts: string[] = [];
    const edits: Record<string, string> = {};
    for (const [key, value] of Object.entries(this.#edits)) {
      if (value === values[key]) continue;
      edits[key] = value;
      if (this.#base[key] !== values[key] || this.conflicts.get().includes(key)) conflicts.push(key);
    }
    this.#base = values;
    this.#edits = edits;
    this.conflicts.set(conflicts);
    this.#publish();
  }

  edit(key: string, value: string): void {
    const edits = { ...this.#edits };
    if (value === this.#base[key]) delete edits[key];
    else edits[key] = value;
    this.#edits = edits;
    if (!Object.hasOwn(edits, key)) this.conflicts.set(this.conflicts.get().filter((field) => field !== key));
    this.#publish();
  }

  changes(): Fields {
    return this.#edits;
  }

  acknowledge(submitted: Fields): void {
    this.#deferred = undefined;
    // Compare the form as it stands against the newly accepted values. A user may
    // have edited back to the old base while the request was outstanding.
    const current = this.values.get();
    this.#base = { ...this.#base, ...submitted };
    this.#edits = Object.fromEntries(Object.entries(current).filter(([key, value]) => value !== this.#base[key]));
    this.conflicts.set(this.conflicts.get().filter((key) => !Object.hasOwn(submitted, key)));
    this.#publish();
  }

  beginSave(): symbol {
    const submission = Symbol();
    this.#submission = submission;
    this.saving.set(true);
    return submission;
  }

  endSave(submission: symbol): void {
    if (submission !== this.#submission) return;
    this.#submission = undefined;
    const deferred = this.#deferred;
    this.#deferred = undefined;
    if (deferred) this.load(deferred);
    this.saving.set(false);
  }

  reset(): void {
    this.#submission = undefined;
    this.#deferred = undefined;
    this.saving.set(false);
    this.#base = {};
    this.discard();
  }

  discard(): void {
    this.#edits = {};
    this.conflicts.set([]);
    this.#publish();
  }

  #publish(): void {
    this.values.set({ ...this.#base, ...this.#edits });
  }
}
