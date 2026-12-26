// The members of a TypeScript declaration, read from its text: enough of the
// grammar for the .d.ts files and option types that the docs show as tables.

export type Member = {
  name: string;
  // The type on one line, with an object type of several members as `{ ... }`.
  type: string;
  // The type as written, without its comments.
  source: string;
};

/** The source without its comments, and without the lines they stood on. */
export function stripComments(source: string): string {
  return source
    .replace(/("(?:[^"\\\n]|\\.)*"|`[^`]*`)|\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, (_, text) => text ?? "")
    .replace(/[ \t]+$/gm, "")
    .replace(/\n{2,}/g, "\n")
    .trim();
}

// Where the bracket that opens at `open` closes, strings skipped.
function closeOf(text: string, open: number): number {
  let depth = 0;
  for (let i = open; i < text.length; i++) {
    let ch = text[i]!;
    if (ch === '"') i = text.indexOf('"', i + 1);
    else if ("([{".includes(ch)) depth++;
    else if (")]}".includes(ch) && --depth === 0) return i;
  }
  throw new Error("a bracket that does not close");
}

function oneLine(type: string): string {
  let out = "";
  for (let i = 0; i < type.length; i++) {
    if (type[i] !== "{") {
      out += type[i];
      continue;
    }
    let end = closeOf(type, i);
    let object = type.slice(i, end + 1);
    out += object.includes("\n") ? "{ ... }" : object;
    i = end;
  }
  return out
    .replace(/\s+/g, " ")
    .replace(/\(\{ \.\.\. \}(?: & \{ \.\.\. \})+\)/g, "{ ... }")
    .replace(/^ ?\| /, "")
    .trim();
}

/** The members of the first object type in `source`: an interface's body. */
export function membersOf(source: string): Member[] {
  let text = stripComments(source);
  let open = text.indexOf("{");
  if (open < 0) return [];
  let body = text.slice(open + 1, closeOf(text, open));
  let out: Member[] = [];
  let at = 0;
  while (at < body.length) {
    let head = body.slice(at).match(/^[\s;,]*(?:readonly )?(?:"([^"]+)"|([\w$]+))\??:/);
    // A mapped or index signature: not a member with a name.
    let other = head ? null : body.slice(at).match(/^[\s;,]*\[/);
    if (!head && !other) {
      if (body.slice(at).trim().replace(/[;,]/g, "") === "") break;
      throw new Error(`cannot read the member at "${body.slice(at).trim().slice(0, 40)}"`);
    }
    let start = at + (head ?? other)![0].length - (other ? 1 : 0);
    let end = start;
    let generics = 0;
    for (; end < body.length; end++) {
      let ch = body[end]!;
      if (ch === '"') end = body.indexOf('"', end + 1);
      else if ("([{".includes(ch)) end = closeOf(body, end);
      else if (ch === "<") generics++;
      else if (ch === ">" && body[end - 1] !== "=") generics--;
      else if (generics > 0) continue;
      else if (ch === ";" || ch === ",") break;
      // A line break ends a member, unless a union goes on over it.
      else if (ch === "\n" && body.slice(start, end).trim() !== "" && !/^\s*[|&]/.test(body.slice(end))) break;
    }
    if (head) {
      let written = body.slice(start, end);
      out.push({ name: (head[1] ?? head[2])!, type: oneLine(written), source: written });
    }
    at = end;
  }
  return out;
}

/** What a type alias stands for, on one line; undefined for an object type. */
export function aliasOf(source: string): string | undefined {
  let match = stripComments(source).match(/^(?:export )?type \w+ =([\s\S]+)$/);
  if (!match || match[1]!.trim().startsWith("{")) return undefined;
  return oneLine(match[1]!);
}
