/**
 * Placeholder substitution, shared by every translated sentence.
 *
 * The same syntax the application uses, so one sentence reads the same
 * whether the window or the extension renders it: `{}` takes the next
 * argument in order, `{0}` takes one by position, and `{n}` is the count of
 * a plural. `{{` and `}}` are the literal braces.
 *
 * Written here rather than pulled from a library because the set of shapes
 * is closed: a catalogue entry is a sentence with values dropped into it,
 * never an alignment or a precision.
 */

/** Fills `template` with `values`, and `{n}` with `count` when given. */
export function render(template: string, values: readonly unknown[], count?: number): string {
  let out = "";
  let next = 0;

  for (let at = 0; at < template.length; at++) {
    const character = template[at]!;
    const following = template[at + 1];

    if (character === "{" && following === "{") {
      out += "{";
      at++;
    } else if (character === "}" && following === "}") {
      out += "}";
      at++;
    } else if (character === "{") {
      const close = template.indexOf("}", at);
      const end = close === -1 ? template.length : close;
      out += resolve(template.slice(at + 1, end), values, count, () => next++);
      at = end;
    } else {
      out += character;
    }
  }

  return out;
}

/**
 * What one placeholder stands for. An unknown one renders as nothing rather
 * than as an error: a catalogue is translated by a person, and a typo in it
 * must not be able to take a screen down.
 */
function resolve(
  name: string,
  values: readonly unknown[],
  count: number | undefined,
  advance: () => number,
): string {
  if (name === "n") return count === undefined ? "" : String(count);
  const index = name === "" ? advance() : /^\d+$/.test(name) ? Number(name) : -1;
  const value = values[index];
  return value === undefined || value === null ? "" : String(value);
}
