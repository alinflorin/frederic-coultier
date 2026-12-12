import { javascript } from "@codemirror/lang-javascript";
import { highlightTree, tagHighlighter, tags as t } from "@lezer/highlight";

/** A stretch of code and the class of its colour ("" = plain). */
export interface Span {
  text: string;
  cls: string;
}

const highlighter = tagHighlighter([
  { tag: [t.keyword, t.controlKeyword, t.definitionKeyword, t.moduleKeyword, t.operatorKeyword], class: "tk-kw" },
  { tag: [t.string, t.special(t.string), t.regexp], class: "tk-str" },
  { tag: [t.number, t.bool, t.null], class: "tk-num" },
  { tag: [t.comment, t.lineComment, t.blockComment], class: "tk-com" },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], class: "tk-fn" },
  { tag: [t.propertyName], class: "tk-prop" },
]);

/** JavaScript split into coloured spans (the text of the spans joined is `code`). */
export function highlightJs(code: string): Span[] {
  const tree = javascript().language.parser.parse(code);
  const spans: Span[] = [];
  let at = 0;
  highlightTree(tree, highlighter, (from, to, cls) => {
    if (from > at) spans.push({ text: code.slice(at, from), cls: "" });
    spans.push({ text: code.slice(from, to), cls });
    at = to;
  });
  if (at < code.length) spans.push({ text: code.slice(at), cls: "" });
  return spans;
}
