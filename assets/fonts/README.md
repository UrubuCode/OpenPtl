# Inter

`Inter-Variable.ttf`, by the Inter Project Authors, under **OFL-1.1-RFN**
(SIL Open Font License 1.1 with a Reserved Font Name). The file is shipped
unmodified, which is what the reserved name allows: a *modified* copy may not
be called Inter.

It is here because it was not here. `ui/theme/typography.slint` asked for
"Inter" and relied on a system fallback, and on a machine without Inter —
which is every Windows machine, since Inter is not a system font — Slint
resolved the stack `[Inter, SystemUi, SansSerif]` down to plain Segoe UI.

That had a consequence nobody noticed: **Segoe UI has no weight 500**, so
`Type.weight-medium` rendered identically to regular. Every "medium" emphasis
in the product — the current rail item, the current tab, the sidebar group
labels — was doing nothing at all.

Shipping the font also makes the product look the same on every machine, and
gives a variable weight axis, which is what lets the dark theme ask for 450
instead of 400.

Source: <https://fonts.google.com/specimen/Inter/license>
