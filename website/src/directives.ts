// Pull directives: `{{ provider path/to/source.ts Symbol }}` alone on a line in
// a docs page, replaced by generated HTML before the markdown is parsed.
//
// The page decides what to show and says where it comes from; the source file
// stays the single copy. A directive that cannot be resolved (unknown provider,
// unreadable file, missing symbol) fails the build: it names a declaration by
// hand, so a rename in the source must not silently blank a page.
//
// A prop table is written by hand, and checked: the directive above it names
// where the props come from, the build adds the Type column from the source,
// and a prop the table lacks, or a row that names no prop, fails the build. An
// options table of a sol command is checked in the same way. What fails is
// collected, so one build names every error.
//
// Paths are repo-relative, and readable as-is by someone browsing docs/ raw,
// which is the whole reason the path is in the directive rather than implied.
// One caveat, worth the simplicity: a directive is replaced wherever it appears,
// including inside a fenced code block, so a page cannot show one literally.

import { file } from "flux:fs";
import { escapeHtml, highlight, slugOf } from "./markdown.ts";
import { splitDeclarations, type Declaration } from "./reference.ts";
import { aliasOf, membersOf, stripComments, type Member } from "./members.ts";

const ROOT = "..";

// Declarations per source file, parsed once however many symbols a page pulls.
let parsed = new Map<string, Map<string, Declaration>>();
async function declarationsOf(path: string): Promise<Map<string, Declaration>> {
  let cached = parsed.get(path);
  if (!cached) parsed.set(path, (cached = splitDeclarations(unwrapped(await file(ROOT + "/" + path).text()))));
  return cached;
}

// The types of a `flux:*` module stand in a `declare module` block, one
// indent deep: here they stand as the declarations of any other file do.
const MODULE_BLOCK = /^declare module "[^"]+" \{\n([\s\S]*?)\n\}$/gm;
function unwrapped(source: string): string {
  return source.replace(MODULE_BLOCK, (_, body: string) => body.replace(/^  /gm, ""));
}

function code(source: string): string {
  return `<pre><code class="hljs language-typescript">${highlight(source, "typescript")}</code></pre>\n`;
}

// -- The CLI's usage text ---------------------------------------------------

// The CLI keeps its whole usage text in one template (src/lib/usage.ts): a
// "Commands:" table, then blocks of options for one command or several. A
// page shows the command line from it, and its options tables are checked
// against it.
const CLI_ARGS = "packages/cli/src/lib/usage.ts";
// An option of a block, as the usage text spells it: `-o, --output <dir>`.
const OPTION = /^ {2,6}(-.*?)(?: {2,}|$)/;
// The options in the block that tells what a command works on, where each one
// follows the file argument.
const FILE_OPTION = /<file> (--\w+)/;

type Command = { name: string; args: string; options: Set<string> };

let commands: Map<string, Command> | undefined;
async function commandsOf(): Promise<Map<string, Command>> {
  if (commands) return commands;
  let source = await file(ROOT + "/" + CLI_ARGS).text();
  let usage = source.match(/const USAGE = `Usage: sol[^`]*`/)?.[0].slice("const USAGE = `".length, -1) ?? "";
  let [, commandsText = "", optionsText = ""] = usage.match(/Commands:\n([\s\S]*?)\n\n([\s\S]*)/) ?? [];
  commands = new Map();
  for (let line of commandsText.split("\n")) {
    let m = line.match(/^\s+(\S+)(.*?)\s{2,}(.+)$/);
    if (m) commands.set(m[1]!, { name: m[1]!, args: m[2]!.trim(), options: new Set() });
  }
  for (let block of optionsText.split("\n\n")) {
    let [, names, title, text] = block.match(/^([a-z/]+)( options:|: what the command works on)\n([\s\S]*)$/) ?? [];
    // "Global options:" is about sol itself.
    if (!names && block.startsWith("Global options:")) continue;
    if (!names) throw new Error(`${CLI_ARGS} has a block that is no list of options: ${block.split("\n")[0]}`);
    let spelling = title === " options:" ? OPTION : FILE_OPTION;
    let options = text!.split("\n").flatMap((line) => line.match(spelling)?.[1] ?? []);
    for (let name of names.split("/")) {
      let command = commands.get(name);
      if (!command) throw new Error(`${CLI_ARGS} has options for ${name}, which is no command`);
      for (let option of options) command.options.add(option);
    }
  }
  return commands;
}

async function commandOf(name: string): Promise<Command> {
  let command = (await commandsOf()).get(name);
  if (!command) throw new Error(`no command ${name} in ${CLI_ARGS}`);
  return command;
}

// Drop what was read from sources, so a dev rebuild reads them again.
export function clearSourceCache(): void {
  parsed.clear();
  commands = undefined;
  elements = undefined;
}

// -- Prop tables --------------------------------------------------------------

// The JSX elements, each a sum of the interfaces in TYPES.
const ELEMENTS = "packages/core/jsx-runtime.d.ts";
const TYPES = "packages/core/src/types.d.ts";
// Exported for the checker, not for a reader: ElementChildrenAttribute tells
// TypeScript which prop gets the JSX children, and Pct is a brand that only
// `pct()` makes, which the Layout page explains.
const NOT_FOR_READERS = ["ElementChildrenAttribute", "Pct"];
// In every element's sum: the `ref` callback, which the Elements page explains.
const REF_INTERFACE = "ElementRef";
// A word of a type up to this long stays on one line in the Type column.
const UNBROKEN_TYPE_WORD = 28;

/** A page as the directives see it, before any of them is resolved. */
export type DirectivePage = { url: string; body: string };

type Prop = Member & { owner: string };

// Every prop of the interfaces, inherited ones included. The first interface
// that has a prop wins, as the most derived one does in TypeScript.
async function propsOf(path: string, names: string[]): Promise<Map<string, Prop>> {
  let declarations = await declarationsOf(path);
  let out = new Map<string, Prop>();
  for (let name of names) {
    let declaration = declarations.get(name);
    if (!declaration) throw new Error(`no declaration ${name} in ${path}`);
    for (let member of membersOf(declaration.source))
      if (!out.has(member.name)) out.set(member.name, { ...member, owner: name });
    for (let [prop, inherited] of await propsOf(path, declaration.extends))
      if (!out.has(prop)) out.set(prop, inherited);
  }
  return out;
}

let elements: Map<string, string[]> | undefined;
async function elementsOf(): Promise<Map<string, string[]>> {
  if (elements) return elements;
  let source = await file(ROOT + "/" + ELEMENTS).text();
  let block = source.match(/interface IntrinsicElements \{[\s\S]*?\n  \}/)?.[0];
  if (!block) throw new Error(`no IntrinsicElements map in ${ELEMENTS}`);
  elements = new Map(
    membersOf(block).map((m) => [m.name, m.type.split("&").map((s) => s.trim()).filter((s) => s !== REF_INTERFACE)]),
  );
  return elements;
}

const DIRECTIVE = /^\{\{ *(.+?) *\}\}$/gm;
const TABLE_AFTER = /^\n+((?:\|.*(?:\n|$))+)/;
const OPTIONS_TABLE = /^\{\{ *options +(.+?) *\}\}\n+((?:\|.*(?:\n|$))+)/gm;

function cellsOf(row: string): string[] {
  return row.replace(/^\|\s*|\s*\|$/g, "").split(/\s*(?<!\\)\|\s*/);
}

// What the first cell of a row names: its code words.
function namesIn([first]: string[]): string[] {
  return [...first!.matchAll(/`([^`]+)`/g)].map((m) => m[1]!.replace(/\\\|/g, "|"));
}

// The options that the tables name: by the URL of the page, then by command.
let optionRows = new Map<string, Map<string, Set<string>>>();

// Where the pages explain each name: the page and the heading above it. A type
// in a prop table links there; a type no page explains is written out.
let explained = new Map<string, { url: string; anchor: string; how: "decl" | "values" | "fields" }>();
// The names of TYPES that reach a reader: explained, on an element's page, or
// written out in a Type column.
let shown = new Set<string>();

/**
 * Read which declarations the pages explain. Runs before resolveDirectives,
 * and adds to the same `problems`.
 */
export function indexDirectives(pages: DirectivePage[], problems: string[]): void {
  explained.clear();
  shown.clear();
  optionRows.clear();
  for (let { url, body } of pages) {
    let rowsOf = new Map<string, Set<string>>();
    optionRows.set(url, rowsOf);
    for (let [, names, table] of body.matchAll(OPTIONS_TABLE)) {
      let options = table!.trimEnd().split("\n").slice(2).flatMap((row) => namesIn(cellsOf(row)));
      for (let name of names!.split(/\s+/)) {
        let rows = rowsOf.get(name) ?? new Set<string>();
        for (let option of options) {
          if (rows.has(option)) problems.push(`${url}: ${option} of sol ${name} is in two rows`);
          rows.add(option);
        }
        rowsOf.set(name, rows);
      }
    }
    let anchor = "";
    for (let line of body.split("\n")) {
      let heading = line.match(/^##+ (.+)$/);
      if (heading) anchor = "#" + slugOf(heading[1]!);
      let match = line.match(/^\{\{ *(decl|values|fields) +\S+ +(.+?) *\}\}$/);
      if (!match) continue;
      for (let name of match[2]!.split(/\s+/)) {
        explained.set(name, { url, anchor, how: match[1] as "decl" | "values" | "fields" });
        shown.add(name);
      }
    }
  }
}

// Text as it stands in a table cell: everything markdown or HTML could read
// is an entity.
function literal(text: string): string {
  return text.replace(/[^\w .,:;=-]|_/g, (ch) => `&#${ch.codePointAt(0)};`);
}

// A type as the Type column shows it: a name that a page explains is a link,
// any other alias of the file is written out, and the forms that only help the
// checker are simplified.
async function typeCell(path: string, type: string, url: string): Promise<string> {
  let declarations = await declarationsOf(path);
  let write = (text: string): string =>
    text.replace(/"[^"]*"|[A-Za-z_]\w*/g, (name, at: number) => {
      let declaration = declarations.get(name);
      if (!declaration || explained.has(name)) return name;
      let alias = aliasOf(declaration.source);
      if (alias === undefined) return name;
      shown.add(name);
      let written = write(alias);
      let binds = /^(\[\]| &)/.test(text.slice(at + name.length)) || text.slice(0, at).endsWith("& ");
      return binds && written.includes(" | ") ? `(${written})` : written;
    });
  let text = write(type)
    .replace(/\(string & \{\}\)/g, "string")
    .replace(/Omit<(\w+), [^>]*>/g, "$1");
  let words = text.split(" ").map((word) => {
    let html = "";
    let at = 0;
    for (let match of word.matchAll(/"[^"]*"|[A-Za-z_]\w*/g)) {
      let target = explained.get(match[0]);
      if (!target) continue;
      let href = (target.url === url ? "" : target.url + "/") + target.anchor;
      html += literal(word.slice(at, match.index)) + `<a href="${href}">${literal(match[0])}</a>`;
      at = match.index! + match[0].length;
    }
    html += literal(word.slice(at));
    return word.length <= UNBROKEN_TYPE_WORD ? `<span class="nobr">${html}</span>` : html;
  });
  return `<code>${words.join(" ")}</code>`;
}

// The hand-written table with its Type column added. `props` are the props a
// row can name; returns the ones the rows did name.
async function withTypes(path: string, table: string, props: Map<string, Prop>, url: string) {
  let [head, rule, ...rows] = table.trimEnd().split("\n");
  let join = ([first, ...rest]: string[], type: string) => `| ${[first, type, ...rest].join(" | ")} |`;
  let columns = cellsOf(head!).length;
  let named = new Set<string>();
  let out = [join(cellsOf(head!), "Type"), join(cellsOf(rule!), "---")];
  for (let row of rows) {
    let own = cellsOf(row);
    if (own.length !== columns) throw new Error(`the row "${row}" has ${own.length} cells, not ${columns}`);
    let names = namesIn(own);
    if (names.length === 0) throw new Error(`the row "${row}" names no prop`);
    let types = new Set<string>();
    for (let name of names) {
      let prop = props.get(name);
      if (!prop) throw new Error(`${name} is no prop here`);
      if (named.has(name)) throw new Error(`${name} is in two rows`);
      named.add(name);
      types.add(await typeCell(path, prop.type, url));
    }
    if (types.size > 1) throw new Error(`${names.join(", ")} have different types and need rows of their own`);
    out.push(join(own, [...types][0]!));
  }
  return { markdown: propsTable(out.join("\n")), named };
}

// The class is for the phone, where each row becomes a block (site.css). The
// header row is not there, so a third of four cells, the default, needs its
// header as a label.
function propsTable(table: string): string {
  let [, , third, last] = cellsOf(table.slice(0, table.indexOf("\n")));
  // A CSS string in an HTML attribute.
  let text = (third ?? "").replace(/['\\]/g, "\\$&");
  let label = last === undefined ? "" : ` style="--label: '${literal(text)}: '"`;
  return `\n<div class="props"${label}>\n\n${table.trimEnd()}\n\n</div>\n`;
}

// The names of the element tables of a page: each element, with the props its
// tables named.
type ElementTables = Map<string, Set<string>>;

// The fields of `shared`, which `taker` takes too, are explained on the page
// or on one to which it links.
function checkShared(shared: string, taker: string, { url, body }: DirectivePage): void {
  let page = explained.get(shared);
  if (page?.how !== "fields") throw new Error(`${taker} takes ${shared}, which no page has a table of`);
  if (page.url !== url && !body.includes(`](${page.url}/`))
    throw new Error(`${taker} takes ${shared}, and the page has no link to ${page.url}/`);
}

// What the page `url` still owes its elements: every prop of theirs is in a
// table of the page, or on the page that explains its interface, to which this
// one links.
async function checkElements(url: string, body: string, tables: ElementTables): Promise<string[]> {
  let problems = new Set<string>();
  for (let [element, named] of tables) {
    let interfaces = (await elementsOf()).get(element)!;
    for (let name of interfaces) shown.add(name);
    let props = await propsOf(TYPES, interfaces);
    for (let [name, { owner }] of props) {
      shown.add(owner);
      if (named.has(name)) continue;
      let shared = explained.get(owner);
      if (shared?.how !== "fields") {
        problems.add(`${name} of <${element}> (${owner}) is in no table`);
        continue;
      }
      try {
        checkShared(owner, `<${element}>`, { url, body });
      } catch (error) {
        problems.add((error as Error).message);
      }
    }
  }
  return [...problems];
}

type Resolved = { html: string; consumed?: number };
// `rest` is what follows the directive on the page.
type Context = { url: string; body: string; rest: string; tables: ElementTables };
type Provider = (args: string[], context: Context) => Promise<Resolved>;

function tableIn(context: Context): { table: string; consumed: number } {
  let match = context.rest.match(TABLE_AFTER);
  if (!match) throw new Error("a table must follow");
  return { table: match[1]!, consumed: match[0].length };
}

let providers: Record<string, Provider> = {
  // {{ decl <path> <Symbol> }} - one declaration, without its comments: the
  // page explains it.
  async decl([path, name]) {
    if (!path || !name) throw new Error("decl takes <path> <Symbol>");
    let declaration = (await declarationsOf(path)).get(name);
    if (!declaration) throw new Error(`no declaration ${name} in ${path}`);
    // The module's own import prefix and the export say nothing to a reader.
    return { html: code(stripComments(declaration.source).replace(/^export /, "").replace(/\bgpu\./g, "")) };
  },

  // {{ values <path> <Alias> }} - the strings of a union, as a line of code
  // words: for one too long for a Type column.
  async values([path, name]) {
    if (!path || !name) throw new Error("values takes <path> <Alias>");
    let alias = aliasOf((await declarationsOf(path)).get(name)?.source ?? "");
    let values = [...(alias ?? "").matchAll(/"[^"]*"/g)].map((m) => m[0]);
    if (values.length === 0) throw new Error(`no union of strings ${name} in ${path}`);
    return { html: `<p>${values.map((v) => `<code class="nobr">${escapeHtml(v)}</code>`).join(" ")}</p>\n` };
  },

  // {{ fields <path> <Interface>... }} - the table below it, of the fields the
  // interfaces declare themselves (`Interface.member` for the fields of an
  // object type written in place). All of them must be in it.
  async fields([path, ...names], context) {
    if (!path || names.length === 0) throw new Error("fields takes <path> <Interface>...");
    let declarations = await declarationsOf(path);
    let props = new Map<string, Prop>();
    for (let name of names) {
      let [owner, inner] = name.split(".") as [string, string?];
      let declaration = declarations.get(owner);
      if (!declaration) throw new Error(`no declaration ${owner} in ${path}`);
      for (let base of inner ? [] : declaration.extends) checkShared(base, owner, context);
      let members = membersOf(declaration.source);
      if (inner) members = membersOf(members.find((m) => m.name === inner)?.source ?? "");
      if (members.length === 0) throw new Error(`${name} has no fields`);
      for (let member of members) if (!props.has(member.name)) props.set(member.name, { ...member, owner });
    }
    let { table, consumed } = tableIn(context);
    let { markdown, named } = await withTypes(path, table, props, context.url);
    let missing = [...props.keys()].filter((name) => !named.has(name));
    if (missing.length > 0) throw new Error(`not in the table: ${missing.join(", ")}`);
    return { html: markdown, consumed };
  },

  // {{ element <name>... }} - the table below it, of props that each of the
  // JSX elements takes. A page can have several; checkElements looks at them
  // together.
  async element(names, context) {
    if (names.length === 0) throw new Error("element takes <name>...");
    let all: Map<string, Prop>[] = [];
    for (let name of names) {
      let interfaces = (await elementsOf()).get(name);
      if (!interfaces) throw new Error(`no element ${name} in ${ELEMENTS}`);
      all.push(await propsOf(TYPES, interfaces));
    }
    let common = new Map(
      [...all[0]!].filter(([name, prop]) => all.every((props) => props.get(name)?.type === prop.type)),
    );
    let { table, consumed } = tableIn(context);
    let { markdown, named } = await withTypes(TYPES, table, common, context.url);
    for (let name of names) {
      let before = context.tables.get(name) ?? new Set<string>();
      context.tables.set(name, new Set([...before, ...named]));
    }
    return { html: markdown, consumed };
  },

  // {{ usage <command> }} - the command line of a sol command. Every option of
  // the command must be in its options tables on the page. A command without
  // a table must link to a page where the tables of one command have them all.
  async usage([name], { url, body }) {
    if (!name) throw new Error("usage takes <command>");
    let command = await commandOf(name);
    let missingIn = (rows: Set<string>) => [...command.options].filter((option) => !rows.has(option));
    let own = optionRows.get(url)?.get(name);
    let linked = [...optionRows].filter(([page]) => body.includes(`](${page}/`)).flatMap(([, rowsOf]) => [...rowsOf.values()]);
    if (own || !linked.some((rows) => missingIn(rows).length === 0)) {
      let missing = missingIn(own ?? new Set());
      if (missing.length > 0) throw new Error(`in no options table: ${missing.join(", ")}`);
    }
    return { html: `<pre><code>${escapeHtml(`sol ${command.name} ${command.args}`.trimEnd())}</code></pre>\n` };
  },

  // {{ options <command>... }} - the table below it, of options that each of
  // the commands takes, spelled as the usage text spells them.
  async options(names, context) {
    if (names.length === 0) throw new Error("options takes <command>...");
    let { table, consumed } = tableIn(context);
    for (let row of table.trimEnd().split("\n").slice(2)) {
      let options = namesIn(cellsOf(row));
      if (options.length === 0) throw new Error(`the row "${row}" names no option`);
      for (let option of options) {
        for (let name of names)
          if (!(await commandOf(name)).options.has(option)) throw new Error(`${option} is no option of sol ${name}`);
      }
    }
    return { html: propsTable(table), consumed };
  },
};

/**
 * Resolve every directive in a page body. What fails goes to `problems`, with
 * `doc` as the name of the page; the page is then not fit to publish.
 */
export async function resolveDirectives({ url, body }: DirectivePage, doc: string, problems: string[]): Promise<string> {
  let out = "";
  let at = 0;
  let tables: ElementTables = new Map();
  // A table that failed named nothing: its props are not missing from the page.
  let tableFailed = false;
  for (let match of body.matchAll(DIRECTIVE)) {
    let [name, ...args] = match[1]!.split(/\s+/);
    let provider = providers[name ?? ""];
    if (!provider) {
      problems.push(`${doc}: unknown pull directive "${name}"`);
      continue;
    }
    let end = match.index! + match[0].length;
    let resolved: Resolved;
    try {
      resolved = await provider(args, { url, body, rest: body.slice(end), tables });
    } catch (error) {
      problems.push(`${doc}: {{ ${match[1]} }}: ${(error as Error).message}`);
      tableFailed ||= name === "element";
      continue;
    }
    out += body.slice(at, match.index) + resolved.html;
    at = end + (resolved.consumed ?? 0);
  }
  if (!tableFailed) for (let problem of await checkElements(url, body, tables)) problems.push(`${doc}: ${problem}`);
  return out + body.slice(at);
}

/** Elements that no page has a table of. */
export async function undocumentedElements(bodies: string[]): Promise<string[]> {
  let named = new Set(bodies.flatMap((body) => [...body.matchAll(/^\{\{ *element +(.+?) *\}\}$/gm)].flatMap((m) => m[1]!.split(/\s+/))));
  return [...(await elementsOf()).keys()].filter((name) => !named.has(name));
}

/**
 * Exported declarations of the element types that reach no page, for the build
 * to report. Runs after every page is resolved.
 */
export async function unshownTypes(): Promise<string[]> {
  let all = await declarationsOf(TYPES);
  return [...all.values()].filter((d) => d.exported && !shown.has(d.name) && !NOT_FOR_READERS.includes(d.name)).map((d) => d.name);
}

/** Sol commands the CLI offers and no page shows. */
export async function undocumentedCommands(bodies: string[]): Promise<string[]> {
  let pulled = new Set(bodies.flatMap((body) => [...body.matchAll(/^\{\{ *usage +(\S+) *\}\}$/gm)].map((m) => m[1]!)));
  return [...(await commandsOf()).keys()].filter((name) => !pulled.has(name));
}
