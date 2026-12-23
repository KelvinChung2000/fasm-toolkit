# Grammar of FASM++ version 2

This page gives the syntax of a file that starts with `fasmpp 2`. The
[README](https://github.com/KelvinChung2000/fasm-toolkit#fasm) says what the statements mean.

In the rules, `[ ]` is optional, `{ }` is any number of times, also none, and `|` is a choice. Text in
quotes stands for itself. A word in capitals is a [token](#tokens).

## File and statements

```text
file        = "fasmpp" "2" END "design" name "for" STRING END { import END } { statement END }

import      = "import" STRING [ "as" name ]

statement   = macro | function | for | if | return
            | assignment | path | call | configuration | feature

macro       = "macro" name [ "<" parameter { "," parameter } ">" ] parameters block
function    = "fn" name parameters "->" type block
parameters  = "(" [ parameter { "," parameter } [ "," ] ] ")"
parameter   = name ":" type
type        = "Int" | "Bool" | "Str" | "Bits" | "Loc" | "Offset" | "Bel" [ "<" name ">" ] | "Wire" | "Pip"
            | "Pin" | "Net" | "Macro" | "Instance" | "List" "<" type ">"

block       = "{" [ END ] { statement END } "}"
for         = "for" name "in" expression block
if          = "if" expression block { "else" "if" expression block } [ "else" block ]
return      = "return" expression

assignment  = target "=" ( path | path_list | configuration | expression )
target      = name { "." name | "[" expression "]" }
call        = postfix arguments
```

## Paths

```text
path        = expression link expression { link expression }
link        = "->" | "~>"
path_list   = "[" path { "," path } [ "," ] "]"
```

## Configurations and features

```text
configuration = expression entries
entries       = "{" [ END ] { ( entry | entry_for | entry_if ) END } "}"
entry_for     = "for" name "in" expression entries
entry_if      = "if" expression entries { "else" "if" expression entries } [ "else" entries ]
entry         = name { "." name } [ bits | "[" expression "]" ] [ "=" expression ] [ annotations ]

feature       = WORD { "." WORD } [ bits | "[" INT "]" ] [ "=" ( INT | VALUE ) ] [ annotations ]
bits          = "[" INT ":" INT "]"
annotations   = "{" annotation { "," annotation } "}"
annotation    = ANNOTATION_NAME "=" STRING
```

## Expressions

```text
expression  = xor { "|" xor }
xor         = and { "^" and }
and         = comparison { "&" comparison }
comparison  = range [ ( "==" | "!=" | "<" | "<=" | ">" | ">=" ) range ]
range       = sum [ ".." sum ]
sum         = product { ( "+" | "-" | "~+" ) product }
product     = unary { "*" unary }
unary       = [ "~" | "-" ] postfix
postfix     = primary { "." name [ generics ] | "/" name | "[" expression "]" | arguments }
arguments   = "(" [ argument { "," argument } [ "," ] ] ")"
argument    = path | expression
generics    = "<" expression { "," expression } ">"
primary     = name [ generics ] | INT | VALUE | STRING | "true" | "false" | list
            | "(" expression ")" | offset
offset      = "(" expression "," expression ")"
list        = "[" [ expression { "," expression } [ "," ] ] "]"
name        = NAME | QUOTED_NAME
```

## Tokens

| Token | Text |
|---|---|
| `NAME` | Letters, digits and `_`, without a digit at the start. The words below are not names |
| `QUOTED_NAME` | One or more characters between backticks, as in `` `u_core/q[3]` ``. It has no backtick and no line end |
| `WORD` | A `NAME` with a letter at the start. If it is one of the words below, it is in backticks |
| `INT` | Decimal digits. One `_` can be between two of them, as in `1_000` |
| `VALUE` | FASM value: an `INT` for the width, or none, then `'`, one of `h`, `b`, `d` and `o`, and the digits, as in `16'hFF` |
| `STRING` | Text on one line in double quotes. `\"` stands for `"`, and `\\` for `\` |
| `ANNOTATION_NAME` | Letters, digits and `_`, with a letter or a `.` at the start |
| `END` | End of a line, with the blank lines and the comment lines after it. It is empty before a `}` and at the end of the file |

These words need backticks as a name: `import`, `as`, `macro`, `fn`, `for`, `in`, `if`, `else`,
`return`, `true` and `false`.

A comment is from a `#` to the end of the line. It can be at every `END`. In a list in `( )` or `[ ]`,
it can be after the first bracket, after a comma and after the last item.

## Rules outside the grammar

- `fasmpp 2` is the first line of the file. A comment cannot be above it.
- A line can end between any two tokens in `( )` and `[ ]`. Other statements are on one line, up to
  the `{` of a block. A `{` and an `else` are on the line of the text before them.
- `bits` and `annotations` are on one line.
- Spaces are free between tokens, except before a `<` in an expression. The `<` of `generics` follows
  its name without a space. The `<` of a comparison has a space before it.
- A comparison with `<`, `<=`, `>` or `>=` in `< >` needs `( )` around it, as in `m<(a < b)>`. One
  with `==` or `!=` needs none, as in `m<a == b>`. `m<a>` is not an operand of `<`, `<=`, `>` or `>=`.
- `( )` around a whole expression changes nothing, so `(stage)<4>` is `stage<4>`.
- After a `=` and a number alone, a `{` starts annotations and not a configuration.
- If the first name of a line is a tile, the line is a feature or the configuration of a Bel in that
  tile.
- A macro and a function are only at file level, and a `return` is only in a function. A list is only
  the last step of a path.
- Brackets, braces and `< >` nest at most 256 levels deep. An `INT` in an expression is at most
  9223372036854775807.
