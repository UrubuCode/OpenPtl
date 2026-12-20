# Catalogues

One file per language, named after its BCP 47 tag: `pt-BR.json`.

**English is not a file here.** It is the key. A sentence is written in
English inside the code — `@tr("Unlock vault")` in Slint, `lang::tr("Unlock
vault")` in Rust — and a catalogue maps that sentence to its translation:

```json
{ "Unlock vault": "Destrancar cofre" }
```

An entry nobody wrote, or wrote empty, falls back to the English sentence on
its own, one sentence at a time. So a half-translated catalogue is a mixed
screen, never a broken one.

## Placeholders

`{}` takes the next value in order, `{0}` takes one by position, `{n}` is the
count of a plural, and `{{` is a literal brace. A translation may reorder
them; it must not invent one the English sentence does not have.

## Plurals

The value becomes a list, in the order the language's rule numbers the forms:

```json
{
  "@plural": "nplurals=2; plural=(n > 1);",
  "{n} file": ["{n} arquivo", "{n} arquivos"]
}
```

`@plural` is the only key that is not a sentence. Without it the file counts
the way English does: one form for exactly one, another for everything else.

## Two meanings, one English word

Prefix the key with the context and a `\u0004`, which is how gettext itself
packs one:

```json
{ "month\u0004May": "maio" }
```

In Slint that is `@tr("month" => "May")`.

## Never translated

Logs, the journal, the MCP channel, the routes under `src/http` and the
browser channel are English always. A report has to be readable by whoever
receives it, and an error code is an identifier rather than a sentence.

## Adding a language

Drop the file in, then add one line to `BUNDLED` in `src/lang/catalog.rs` and
one to `NAMES` in `src/lang/locale.rs`. Catalogues are compiled into the
binary and never read from disk: the approval dialogs are where the person
decides, and a file any process of this user could rewrite would be able to
reword the question they are answering.
