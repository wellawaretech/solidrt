# Element vocabulary

This table gives each JSX element and the prop interfaces that it takes. All
the elements also have `ref`, which the table does not show.

{{ intrinsics packages/core/jsx-runtime.d.ts }}

A row is the sum of its parts. For example, `<rect>` takes paint props,
pointer props and layout props. `<d-rect>` takes detached geometry in place of
the layout props. The [reference pages](/core/#reference) show the interfaces
in the table.

## Clearing a prop

To set a prop back to its default, write `undefined` or `null` to it. The
default is the value that the prop had before you set it. It can be different
for each type of element. Thus, the reactive pattern `scale={style()?.scale}`
is safe. When the binding clears, the element goes back to its default, and
there is no error.

When you clear a prop on a `span`, the run inherits from its paragraph again.

Content props are the exception. `text` on a span and `d` on a path must have
a value.

A value of the wrong type is always an error.
