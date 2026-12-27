# Document model

The value model behind `RichTextEditor`: a `Document` is `{ text, runs, blocks }` - plain text plus attributed runs (inline formatting) and per-paragraph blocks. `plainDocument(text)` builds one from a string; `createDocumentBuffer(doc)` wraps one in the editing API (`format`, `formatBlock`, `insertAtom`, `attributes`, `blockAttributes`, selection and edits) that `editorRef` hands out. `ATOM` is the inline-atom placeholder character (U+FFFC) for embedded objects.

`formatBlock` takes a patch for every selected paragraph, or a function that gives each paragraph its own patch from the attributes it has. `indentBy(steps)` is such a function: it moves a paragraph that many levels, from no `indent` to the deepest level (8).

A paragraph ends at `"\n"`. Another line break, such as U+2028, starts a new line in the same paragraph.

The shapes (`Document`, `DocumentRun`, `Attributes`, `AttributePatch`, `DocumentBuffer`) are exported so an app can build, inspect, persist, and transform documents outside the editor.
